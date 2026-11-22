import { copyFile, cp, existsSync, mkdir, readFile, readdir, rm, stat, writeAtomic } from "@coda/file";
import { dirname, join, resolve } from "node:path";

if (process.platform !== "darwin") {
  throw new Error("Tauri iOS 构建仅支持在 macOS 主机执行。");
}

const mobileRoot = resolve(import.meta.dir, "..");
const projectRoot = resolve(mobileRoot, "../../..");
const shellRoot = join(projectRoot, "apps/desktop/shell");
const appleSourceRoot = join(shellRoot, "gen/apple/Sources/codaMobile");
const iosAssetsRoot = join(shellRoot, "iosAssets");
const iosConfigPath = join(shellRoot, "tauri.ios.conf.json");
const outRoot = resolve(projectRoot, "build/mobile/tauriIos");
const objDir = join(outRoot, "obj");
const appName = "CodaBot";
const displayName = "Coda Bot";
const bundleId = "com.coda.mobile";
const deploymentTarget = "15.0";
const rustTarget = "aarch64-apple-ios";
const profile = process.env.iosProfile === "release" ? "release" : "debug";

const accountOrigin = process.env.CODA_DESKTOP_ACCOUNT_ORIGIN?.trim() ?? "";
if (!accountOrigin) {
  throw new Error("构建 iOS 应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN（例如 https://auth.codabot.app）。");
}

const rootPackage = JSON.parse(await readFile(join(projectRoot, "package.json"), "utf8")) as { version?: string };
const version = rootPackage.version?.trim() ?? "";
const versionMatch = /^(\d+)\.(\d+)\.(\d+)(?:-(dev|alpha|beta|rc)\.([1-9]\d*))?$/.exec(version);
if (!versionMatch) {
  throw new Error("iOS 版本号必须为 X.Y.Z 或 X.Y.Z-(dev|alpha|beta|rc).N。");
}
const major = Number(versionMatch[1]);
const minor = Number(versionMatch[2]);
const patch = Number(versionMatch[3]);
const stage = (versionMatch[4] ?? "stable") as "dev" | "alpha" | "beta" | "rc" | "stable";
const stageSequence = versionMatch[5] ? Number(versionMatch[5]) : 0;
const stageOrder = { dev: 0, alpha: 1, beta: 2, rc: 3, stable: 4 } as const;
const buildNumber = major * 100000000 + minor * 1000000 + patch * 10000 + stageOrder[stage] * 1000 + stageSequence;
const marketingVersion = `${major}.${minor}.${patch}`;

function runSync(cmd: string[], cwd: string, extraEnv?: Record<string, string>) {
  const proc = Bun.spawnSync(cmd, {
    cwd,
    env: { ...process.env, ...extraEnv },
    stdout: "pipe",
    stderr: "pipe",
  });
  if (proc.exitCode !== 0) {
    const out = Buffer.from(proc.stdout).toString("utf8").trim();
    const err = Buffer.from(proc.stderr).toString("utf8").trim();
    throw new Error(`命令执行失败 (${cmd[0]}): ${err || out || `exit ${proc.exitCode}`}`);
  }
  return Buffer.from(proc.stdout).toString("utf8").trim();
}

function runInherited(cmd: string[], cwd: string, extraEnv?: Record<string, string>) {
  const proc = Bun.spawnSync(cmd, {
    cwd,
    env: { ...process.env, ...extraEnv },
    stdout: "inherit",
    stderr: "inherit",
  });
  if (proc.exitCode !== 0) {
    throw new Error(`命令执行失败 (${cmd.join(" ")}): exit ${proc.exitCode}`);
  }
}

async function findTauriSwiftModulesDir(cargoTargetDir: string): Promise<string> {
  const buildDir = join(cargoTargetDir, rustTarget, profile, "build");
  if (!existsSync(buildDir)) {
    throw new Error(`未找到 Cargo 构建输出目录：${buildDir}`);
  }
  const swiftConfig = profile === "release" ? "Release" : "Debug";
  const entries = await readdir(buildDir);
  let bestPath = "";
  let bestMtime = -1;
  for (const name of entries) {
    const candidates: string[] = [];
    if (name.startsWith("tauri-") && !name.startsWith("tauri-plugin-")) {
      candidates.push(join(buildDir, name, "out/swift-rs/Tauri/out/Products", `${swiftConfig}-iphoneos`));
    }
    if (name.startsWith("tauri-plugin-opener-")) {
      candidates.push(
        join(buildDir, name, "out/swift-rs/tauri-plugin-opener/out/Products", `${swiftConfig}-iphoneos`),
        join(buildDir, name, "out/tauri-plugin-opener/arm64-apple-ios", profile, "Modules"),
      );
    }
    for (const modulesDir of candidates) {
      const tauriModule = join(modulesDir, "Tauri.swiftmodule");
      if (!existsSync(tauriModule)) continue;
      const info = await stat(tauriModule);
      if (info.mtimeMs > bestMtime) {
        bestMtime = info.mtimeMs;
        bestPath = modulesDir;
      }
    }
  }
  if (!bestPath) {
    throw new Error("未在 Tauri 构建输出中找到 Tauri.swiftmodule。");
  }
  return bestPath;
}

function detectXcodeDeveloperDir(): string {
  if (process.env.DEVELOPER_DIR?.trim()) {
    return process.env.DEVELOPER_DIR.trim();
  }
  return runSync(["xcode-select", "-p"], projectRoot);
}

if (!existsSync(iosConfigPath)) {
  throw new Error(`未找到 iOS Tauri 配置：${iosConfigPath}`);
}
const cargo = Bun.which("cargo") || "cargo";
const cargoTargetDir = process.env.CARGO_TARGET_DIR?.trim() || join(outRoot, "cargoTarget");
const developerDir = detectXcodeDeveloperDir();
const baseEnv: Record<string, string> = {
  CARGO_TARGET_DIR: cargoTargetDir,
  CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || "4",
  IPHONEOS_DEPLOYMENT_TARGET: deploymentTarget,
  DEVELOPER_DIR: developerDir,
  CODA_DESKTOP_ACCOUNT_ORIGIN: accountOrigin,
};

console.log(`[ios] 1/4 编译 Rust iOS 静态库 (${rustTarget}, ${profile})…`);
const cargoArgs = ["rustc", "--locked", "-p", "coda-desktop", "--target", rustTarget, "--lib", "--crate-type", "staticlib"];
if (profile === "release") cargoArgs.push("--release");
runInherited([cargo, ...cargoArgs], projectRoot, baseEnv);

const rustStaticLib = join(cargoTargetDir, rustTarget, profile, "libcoda_desktop_lib.a");
if (!existsSync(rustStaticLib)) {
  throw new Error(`未生成 Rust 静态库：${rustStaticLib}`);
}
const swiftModulesDir = await findTauriSwiftModulesDir(cargoTargetDir);

const sdkPath = runSync(["xcrun", "--sdk", "iphoneos", "--show-sdk-path"], projectRoot, baseEnv);
const swiftcPath = runSync(["xcrun", "--sdk", "iphoneos", "--find", "swiftc"], projectRoot, baseEnv);
const toolchainUsrLib = resolve(dirname(swiftcPath), "../lib/swift/iphoneos");
const swiftTarget = `arm64-apple-ios${deploymentTarget}`;

await rm(objDir, { recursive: true, force: true });
await mkdir(objDir, { recursive: true });

console.log("[ios] 2/4 编译原生入口与 SFSafariViewController Swift 插件…");
const swiftObj = join(objDir, "iosAuthPlugin.o");
const mainObj = join(objDir, "main.o");

runInherited(
  [
    "xcrun",
    "--sdk",
    "iphoneos",
    "swiftc",
    "-parse-as-library",
    "-module-name",
    "CodaIosAuth",
    "-target",
    swiftTarget,
    "-sdk",
    sdkPath,
    "-I",
    swiftModulesDir,
    profile === "release" ? "-O" : "-Onone",
    "-c",
    join(appleSourceRoot, "iosAuthPlugin.swift"),
    "-o",
    swiftObj,
  ],
  projectRoot,
  baseEnv,
);

runInherited(
  [
    "xcrun",
    "--sdk",
    "iphoneos",
    "clang++",
    "-arch",
    "arm64",
    `-miphoneos-version-min=${deploymentTarget}`,
    "-isysroot",
    sdkPath,
    "-I",
    appleSourceRoot,
    "-c",
    join(appleSourceRoot, "main.mm"),
    "-o",
    mainObj,
  ],
  projectRoot,
  baseEnv,
);

console.log("[ios] 3/4 链接并组装 CodaBot.app…");
const appBundleDir = join(outRoot, `${appName}.app`);
await rm(appBundleDir, { recursive: true, force: true });
await mkdir(appBundleDir, { recursive: true });
const executablePath = join(appBundleDir, appName);

const frameworks = [
  "UIKit",
  "WebKit",
  "Security",
  "SafariServices",
  "CoreGraphics",
  "Metal",
  "QuartzCore",
  "CoreFoundation",
  "Foundation",
  "UniformTypeIdentifiers",
  "SystemConfiguration",
];
const frameworkArgs = frameworks.flatMap((name) => ["-framework", name]);

runInherited(
  [
    "xcrun",
    "--sdk",
    "iphoneos",
    "clang++",
    "-arch",
    "arm64",
    `-miphoneos-version-min=${deploymentTarget}`,
    "-isysroot",
    sdkPath,
    "-L",
    toolchainUsrLib,
    "-Wl,-rpath,/usr/lib/swift",
    "-Wl,-rpath,@executable_path/Frameworks",
    mainObj,
    swiftObj,
    rustStaticLib,
    ...frameworkArgs,
    "-lc++",
    "-liconv",
    "-lz",
    "-o",
    executablePath,
  ],
  projectRoot,
  baseEnv,
);

const infoPlistPath = join(appBundleDir, "Info.plist");
await copyFile(join(appleSourceRoot, "Info.plist"), infoPlistPath);
const plistUpdates: Array<[string, string, string]> = [
  ["CFBundleDevelopmentRegion", "-string", "zh_CN"],
  ["CFBundleDisplayName", "-string", displayName],
  ["CFBundleExecutable", "-string", appName],
  ["CFBundleIdentifier", "-string", bundleId],
  ["CFBundleName", "-string", displayName],
  ["CFBundleShortVersionString", "-string", marketingVersion],
  ["CFBundleVersion", "-string", String(buildNumber)],
  ["MinimumOSVersion", "-string", deploymentTarget],
];
for (const [key, flag, value] of plistUpdates) {
  runSync(["plutil", "-replace", key, flag, value, infoPlistPath], projectRoot);
}
runSync(["plutil", "-replace", "UIDeviceFamily", "-json", "[1,2]", infoPlistPath], projectRoot);
runSync(["plutil", "-lint", infoPlistPath], projectRoot);

await writeAtomic(join(appBundleDir, "PkgInfo"), "APPL????");
await cp(iosAssetsRoot, join(appBundleDir, "iosAssets"), { recursive: true });

if (!existsSync(join(appBundleDir, "iosAssets/index.html")) || !existsSync(join(appBundleDir, "iosAssets/app.js"))) {
  throw new Error("CodaBot.app 缺少内置 iosAssets 静态页。");
}
if (existsSync(join(appBundleDir, "libbun.so")) || existsSync(join(appBundleDir, "bun"))) {
  throw new Error("iOS 瘦客户端包内禁止包含 Bun 运行时。");
}

const profilePath = process.env.IOS_PROVISIONING_PROFILE?.trim() ?? "";
const teamId = process.env.APPLE_DEVELOPMENT_TEAM?.trim() ?? "";
const explicitIdentity = process.env.IOS_SIGN_IDENTITY?.trim() ?? "";

if (profilePath || explicitIdentity || teamId) {
  if (!profilePath) {
    throw new Error("真机签名需要设置 IOS_PROVISIONING_PROFILE 指向有效的 .mobileprovision 文件。");
  }
  if (!existsSync(profilePath)) {
    throw new Error(`找不到 IOS_PROVISIONING_PROFILE：${profilePath}`);
  }
  if (!teamId && !explicitIdentity) {
    throw new Error("真机签名需要设置 APPLE_DEVELOPMENT_TEAM 或 IOS_SIGN_IDENTITY。");
  }

  console.log("[ios] 4/4 执行真机签名与校验…");
  await copyFile(profilePath, join(appBundleDir, "embedded.mobileprovision"));

  const decodedPlist = runSync(["security", "cms", "-D", "-i", profilePath], projectRoot);
  const decodedProfilePath = join(objDir, "profile.plist");
  await writeAtomic(decodedProfilePath, decodedPlist);
  const profileJson = JSON.parse(
    runSync(["plutil", "-convert", "json", "-o", "-", decodedProfilePath], projectRoot),
  ) as {
    ApplicationIdentifierPrefix?: string[];
    Entitlements?: { "application-identifier"?: string; "com.apple.developer.team-identifier"?: string };
  };
  const prefix = profileJson.ApplicationIdentifierPrefix?.[0];
  const resolvedTeam = teamId || profileJson.Entitlements?.["com.apple.developer.team-identifier"] || "";
  if (!prefix || !resolvedTeam) {
    throw new Error("无法从描述文件解析 AppIdentifierPrefix 或 Team ID。");
  }

  const entitlementsXml = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>application-identifier</key>
  <string>${prefix}.${bundleId}</string>
  <key>com.apple.developer.team-identifier</key>
  <string>${resolvedTeam}</string>
  <key>get-task-allow</key>
  <${profile === "release" ? "false" : "true"}/>
  <key>keychain-access-groups</key>
  <array>
    <string>${prefix}.${bundleId}</string>
  </array>
</dict>
</plist>
`;
  const signedEntitlementsPath = join(objDir, "signed.entitlements");
  await writeAtomic(signedEntitlementsPath, entitlementsXml);

  const signIdentity = explicitIdentity || `Apple Development: (${resolvedTeam})`;
  runInherited(
    [
      "codesign",
      "--force",
      "--sign",
      signIdentity,
      "--entitlements",
      signedEntitlementsPath,
      "--timestamp=none",
      appBundleDir,
    ],
    projectRoot,
  );
  runInherited(["codesign", "--verify", "--deep", "--strict", appBundleDir], projectRoot);
} else {
  console.log("[ios] 4/4 未提供真机签名环境变量，保留无签名编译骨架（验证二进制架构与 plist）。");
}

const fileDesc = runSync(["file", executablePath], projectRoot);
if (!fileDesc.includes("Mach-O 64-bit executable arm64")) {
  throw new Error(`产物架构异常：${fileDesc}`);
}
console.log(`[ios] 构建完成：${appBundleDir}`);
console.log(`[ios] 架构：${fileDesc}`);
console.log(`[ios] 版本：${marketingVersion} (${buildNumber})，Bundle ID：${bundleId}`);

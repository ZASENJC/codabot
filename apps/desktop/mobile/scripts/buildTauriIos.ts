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
const sourceIconPath = join(projectRoot, "brand/logo/icon/iconWhiteSquare.png");
const privacyManifestSourcePath = join(appleSourceRoot, "PrivacyInfo.xcprivacy");
const outRoot = resolve(projectRoot, "build/mobile/tauriIos");
const objDir = join(outRoot, "obj");
const appName = "CodaBot";
const displayName = "Coda Bot";
const archiveName = "Coda Bot";
const bundleId = "com.coda.mobile";
const deploymentTarget = "15.0";
const rustTarget = "aarch64-apple-ios";
const profile = process.env.iosProfile === "release" ? "release" : "debug";
const archiveRequested = process.env.IOS_ARCHIVE?.trim() === "1";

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

function escapeXml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll("\"", "&quot;")
    .replaceAll("'", "&apos;");
}

interface SigningIdentityEntry {
  sha1: string;
  commonName: string;
}

const allowedSigningPrefixes = [
  "Apple Development:",
  "Apple Distribution:",
  "iPhone Developer:",
  "iPhone Distribution:",
] as const;

const developmentSigningPrefixes = ["Apple Development:", "iPhone Developer:"] as const;
const distributionSigningPrefixes = ["Apple Distribution:", "iPhone Distribution:"] as const;

function resolveSigningIdentity(resolvedTeam: string, hasProvisionedDevices: boolean): string {
  const raw = runSync(["security", "find-identity", "-v", "-p", "codesigning"], projectRoot);
  const teamMarker = `(${resolvedTeam})`;
  const entries: SigningIdentityEntry[] = [];
  const linePattern = /^\s*\d+\)\s+([0-9A-Fa-f]{40})\s+"([^"]+)"(?:\s+\(([^)]+)\))?/;

  for (const line of raw.split(/\r?\n/)) {
    if (line.includes("CSSMERR_")) continue;
    const match = linePattern.exec(line);
    if (!match) continue;
    const sha1 = match[1].toUpperCase();
    const commonName = match[2];
    if (!commonName.includes(teamMarker)) continue;
    if (!allowedSigningPrefixes.some((prefix) => commonName.startsWith(prefix))) continue;
    entries.push({ sha1, commonName });
  }

  if (entries.length === 1) {
    return entries[0].sha1;
  }

  if (entries.length > 1) {
    const preferredPrefixes = hasProvisionedDevices ? developmentSigningPrefixes : distributionSigningPrefixes;
    const preferred = entries.filter((entry) =>
      preferredPrefixes.some((prefix) => entry.commonName.startsWith(prefix)),
    );
    if (preferred.length === 1) {
      return preferred[0].sha1;
    }
    const candidates = (preferred.length > 0 ? preferred : entries)
      .map((entry) => `${entry.commonName} [${entry.sha1.slice(0, 8)}…]`)
      .join("；");
    throw new Error(
      `钥匙串中存在多张匹配团队 ${resolvedTeam} 的签名证书（${candidates}），请显式设置 IOS_SIGN_IDENTITY（SHA-1 指纹或完整证书名）。`,
    );
  }

  throw new Error(
    `未在钥匙串中找到匹配团队 ${resolvedTeam} 的有效 iOS 签名证书，请安装证书或显式设置 IOS_SIGN_IDENTITY。`,
  );
}

interface AppIconSpec {
  size: string;
  idiom: "iphone" | "ipad" | "ios-marketing";
  scale: "1x" | "2x" | "3x";
  pixels: number;
  filename: string;
}

const appIconSpecs: AppIconSpec[] = [
  { size: "20x20", idiom: "iphone", scale: "2x", pixels: 40, filename: "icon-40.png" },
  { size: "20x20", idiom: "iphone", scale: "3x", pixels: 60, filename: "icon-60.png" },
  { size: "29x29", idiom: "iphone", scale: "2x", pixels: 58, filename: "icon-58.png" },
  { size: "29x29", idiom: "iphone", scale: "3x", pixels: 87, filename: "icon-87.png" },
  { size: "40x40", idiom: "iphone", scale: "2x", pixels: 80, filename: "icon-80.png" },
  { size: "40x40", idiom: "iphone", scale: "3x", pixels: 120, filename: "icon-120.png" },
  { size: "60x60", idiom: "iphone", scale: "2x", pixels: 120, filename: "icon-120.png" },
  { size: "60x60", idiom: "iphone", scale: "3x", pixels: 180, filename: "icon-180.png" },
  { size: "20x20", idiom: "ipad", scale: "1x", pixels: 20, filename: "icon-20.png" },
  { size: "20x20", idiom: "ipad", scale: "2x", pixels: 40, filename: "icon-40.png" },
  { size: "29x29", idiom: "ipad", scale: "1x", pixels: 29, filename: "icon-29.png" },
  { size: "29x29", idiom: "ipad", scale: "2x", pixels: 58, filename: "icon-58.png" },
  { size: "40x40", idiom: "ipad", scale: "1x", pixels: 40, filename: "icon-40.png" },
  { size: "40x40", idiom: "ipad", scale: "2x", pixels: 80, filename: "icon-80.png" },
  { size: "76x76", idiom: "ipad", scale: "1x", pixels: 76, filename: "icon-76.png" },
  { size: "76x76", idiom: "ipad", scale: "2x", pixels: 152, filename: "icon-152.png" },
  { size: "83.5x83.5", idiom: "ipad", scale: "2x", pixels: 167, filename: "icon-167.png" },
  { size: "1024x1024", idiom: "ios-marketing", scale: "1x", pixels: 1024, filename: "icon-1024.png" },
];

async function compileAppIcons(
  xcassetsDir: string,
  targetAppDir: string,
  targetInfoPlistPath: string,
  env: Record<string, string>,
) {
  if (!existsSync(sourceIconPath)) {
    throw new Error(`未找到 iOS App Icon 源文件：${sourceIconPath}`);
  }
  const appIconSetDir = join(xcassetsDir, "AppIcon.appiconset");
  await rm(xcassetsDir, { recursive: true, force: true });
  await mkdir(appIconSetDir, { recursive: true });

  // Flatten alpha channel losslessly onto an opaque white RGB 1024x1024 PNG via CoreGraphics/ImageIO.
  const flattenScript = [
    "import Foundation",
    "import CoreGraphics",
    "import ImageIO",
    "import UniformTypeIdentifiers",
    "let srcUrl = URL(fileURLWithPath: CommandLine.arguments[1])",
    "let dstUrl = URL(fileURLWithPath: CommandLine.arguments[2])",
    "guard let source = CGImageSourceCreateWithURL(srcUrl as CFURL, nil),",
    "      let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {",
    "  fputs(\"failed to read source icon\\n\", stderr); exit(1)",
    "}",
    "let width = 1024, height = 1024",
    "let colorSpace = CGColorSpaceCreateDeviceRGB()",
    "guard let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: colorSpace, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else {",
    "  fputs(\"failed to create graphics context\\n\", stderr); exit(1)",
    "}",
    "ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)",
    "ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))",
    "ctx.interpolationQuality = .high",
    "ctx.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))",
    "guard let flat = ctx.makeImage(),",
    "      let dest = CGImageDestinationCreateWithURL(dstUrl as CFURL, UTType.png.identifier as CFString, 1, nil) else {",
    "  fputs(\"failed to create png destination\\n\", stderr); exit(1)",
    "}",
    "CGImageDestinationAddImage(dest, flat, nil)",
    "if !CGImageDestinationFinalize(dest) { fputs(\"failed to finalize png\\n\", stderr); exit(1) }",
  ].join("\n");
  const flattenScriptPath = join(objDir, "flattenIcon.swift");
  const opaqueMasterPath = join(appIconSetDir, "icon-1024.png");
  await writeAtomic(flattenScriptPath, flattenScript);
  runSync(["xcrun", "swift", flattenScriptPath, sourceIconPath, opaqueMasterPath], projectRoot, env);
  await rm(flattenScriptPath, { force: true });

  const alphaCheck = runSync(["sips", "-g", "hasAlpha", opaqueMasterPath], projectRoot);
  if (!/hasAlpha:\s*no\b/i.test(alphaCheck)) {
    throw new Error(`App Icon 去除透明通道失败：${alphaCheck}`);
  }

  const generatedFiles = new Set<string>(["icon-1024.png"]);
  for (const spec of appIconSpecs) {
    if (generatedFiles.has(spec.filename)) continue;
    const outFile = join(appIconSetDir, spec.filename);
    runSync(["sips", "-z", String(spec.pixels), String(spec.pixels), opaqueMasterPath, "--out", outFile], projectRoot);
    generatedFiles.add(spec.filename);
  }

  const rootContents = { info: { author: "coda-build", version: 1 } };
  const iconContents = {
    images: appIconSpecs.map((spec) => ({
      filename: spec.filename,
      idiom: spec.idiom,
      scale: spec.scale,
      size: spec.size,
    })),
    info: { author: "coda-build", version: 1 },
  };
  await writeAtomic(join(xcassetsDir, "Contents.json"), JSON.stringify(rootContents, null, 2));
  await writeAtomic(join(appIconSetDir, "Contents.json"), JSON.stringify(iconContents, null, 2));

  const partialPlistPath = join(objDir, "assetcatalogInfo.plist");
  runSync(
    [
      "xcrun",
      "actool",
      "--compile",
      targetAppDir,
      "--platform",
      "iphoneos",
      "--minimum-deployment-target",
      deploymentTarget,
      "--app-icon",
      "AppIcon",
      "--target-device",
      "iphone",
      "--target-device",
      "ipad",
      "--output-partial-info-plist",
      partialPlistPath,
      xcassetsDir,
    ],
    projectRoot,
    env,
  );

  if (!existsSync(join(targetAppDir, "Assets.car"))) {
    throw new Error("actool 未生成 Assets.car。");
  }

  if (existsSync(partialPlistPath)) {
    const partialJson = JSON.parse(
      runSync(["plutil", "-convert", "json", "-o", "-", partialPlistPath], projectRoot),
    ) as Record<string, unknown>;
    for (const [key, value] of Object.entries(partialJson)) {
      runSync(["plutil", "-replace", key, "-json", JSON.stringify(value), targetInfoPlistPath], projectRoot);
    }
  }
  runSync(["plutil", "-replace", "CFBundleIconName", "-string", "AppIcon", targetInfoPlistPath], projectRoot);
}

async function assembleXcarchive(targetAppDir: string, signed: boolean) {
  const archiveDir = join(outRoot, `${appName}.xcarchive`);
  const archiveAppsDir = join(archiveDir, "Products/Applications");
  const archiveAppDir = join(archiveAppsDir, `${appName}.app`);

  await rm(archiveDir, { recursive: true, force: true });
  await mkdir(archiveAppsDir, { recursive: true });
  runSync(["ditto", targetAppDir, archiveAppDir], projectRoot);

  const appEntries = await readdir(archiveAppDir);
  const iconFiles = appEntries
    .filter((name) => /^AppIcon.*\.png$/i.test(name))
    .sort((a, b) => a.localeCompare(b));
  const iconPathsXml = iconFiles.length > 0
    ? `    <key>IconPaths</key>\n    <array>\n${iconFiles
      .map((name) => `      <string>${escapeXml(`Applications/${appName}.app/${name}`)}</string>`)
      .join("\n")}\n    </array>\n`
    : "";

  const creationDateIso = new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
  const archivePlistXml = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ApplicationProperties</key>
  <dict>
    <key>ApplicationPath</key>
    <string>${escapeXml(`Applications/${appName}.app`)}</string>
    <key>CFBundleIdentifier</key>
    <string>${escapeXml(bundleId)}</string>
    <key>CFBundleShortVersionString</key>
    <string>${escapeXml(marketingVersion)}</string>
    <key>CFBundleVersion</key>
    <string>${escapeXml(String(buildNumber))}</string>
${iconPathsXml}  </dict>
  <key>ArchiveVersion</key>
  <integer>2</integer>
  <key>CreationDate</key>
  <date>${creationDateIso}</date>
  <key>Name</key>
  <string>${escapeXml(archiveName)}</string>
  <key>SchemeName</key>
  <string>codaMobile</string>
</dict>
</plist>
`;

  const archiveInfoPlistPath = join(archiveDir, "Info.plist");
  await writeAtomic(archiveInfoPlistPath, archivePlistXml);
  runSync(["plutil", "-lint", archiveInfoPlistPath], projectRoot);
  runSync(["plutil", "-lint", join(archiveAppDir, "Info.plist")], projectRoot);
  runSync(["plutil", "-lint", join(archiveAppDir, "PrivacyInfo.xcprivacy")], projectRoot);

  if (!signed) {
    console.log(`[ios] 已组装无签名 .xcarchive 候选（不可直接上传 App Store Connect）：${archiveDir}`);
  } else {
    console.log(`[ios] 已组装已签名 .xcarchive：${archiveDir}`);
  }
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
await compileAppIcons(join(objDir, "Assets.xcassets"), appBundleDir, infoPlistPath, baseEnv);
runSync(["plutil", "-lint", infoPlistPath], projectRoot);

if (!existsSync(privacyManifestSourcePath)) {
  throw new Error(`未找到 Apple 隐私清单：${privacyManifestSourcePath}`);
}
const privacyManifestDestPath = join(appBundleDir, "PrivacyInfo.xcprivacy");
await copyFile(privacyManifestSourcePath, privacyManifestDestPath);
runSync(["plutil", "-lint", privacyManifestDestPath], projectRoot);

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
let signed = false;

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
    ProvisionedDevices?: string[];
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

  const hasProvisionedDevices = Array.isArray(profileJson.ProvisionedDevices) && profileJson.ProvisionedDevices.length > 0;
  const signIdentity = explicitIdentity || resolveSigningIdentity(resolvedTeam, hasProvisionedDevices);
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
  signed = true;
} else {
  console.log("[ios] 4/4 未提供真机签名环境变量，保留无签名编译骨架（验证二进制架构与 plist）。");
}

const fileDesc = runSync(["file", executablePath], projectRoot);
if (!fileDesc.includes("Mach-O 64-bit executable arm64")) {
  throw new Error(`产物架构异常：${fileDesc}`);
}
if (archiveRequested) {
  await assembleXcarchive(appBundleDir, signed);
}
console.log(`[ios] 构建完成：${appBundleDir}`);
console.log(`[ios] 架构：${fileDesc}`);
console.log(`[ios] 版本：${marketingVersion} (${buildNumber})，Bundle ID：${bundleId}`);

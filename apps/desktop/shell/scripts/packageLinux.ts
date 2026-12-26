import { $ } from "bun";
import { spawn, spawnSync } from "node:child_process";
import {
  accessSync, chmodSync, constants, copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync,
  readdirSync, readFileSync, realpathSync, rmSync, statSync, writeAtomicSync,
} from "@coda/file";
import { file, write } from "@coda/file/bun";
import { delimiter, dirname, join, resolve } from "node:path";
import desktopConfig from "./desktopConfig";
import { linuxInstallers, linuxPackageFormats, parseVersion, targetsForProduct, tauriStage } from "./releaseShared";

if (process.platform !== "linux" || process.arch !== "x64") {
  throw new Error("Linux 桌面打包需要 Linux x64 环境。");
}

type LinuxPackageFormat = (typeof linuxPackageFormats)[number];

const projectDir = realpathSync(resolve(import.meta.dirname, "../../../.."));
process.chdir(projectDir);

const profile = desktopConfig.app;
const isBot = profile.product === "bot";
const pkgSlug = isBot ? "coda-bot" : profile.slug;
const optDirName = isBot ? "codaBot" : profile.topDirOther;
const flatpakAppId = isBot ? "app.codabot.Coda" : `app.codabot.${profile.topDirOther}`;
const artifactDir = join(tauriStage(), "artifacts");
const version = parseVersion(profile.version);
const packageArch = "x86_64";
const workRoot = resolve("build/desktop/linuxPackages");
const gpgKeyId = process.env.CODA_LINUX_GPG_KEY_ID?.trim() ?? "";
const gpgHomeDir = process.env.CODA_LINUX_GPG_HOMEDIR?.trim() ?? "";
const gpgPassphrase = process.env.CODA_LINUX_GPG_PASSPHRASE ?? "";
if (/[\r\n]/.test(gpgKeyId)) throw new Error("CODA_LINUX_GPG_KEY_ID 不能包含换行符。");
if (/[\r\n]/.test(gpgHomeDir)) throw new Error("CODA_LINUX_GPG_HOMEDIR 不能包含换行符。");
if (/[\r\n]/.test(gpgPassphrase)) throw new Error("CODA_LINUX_GPG_PASSPHRASE 不能包含换行符。");

function resolveRequestedFormats(raw = process.env.CODA_LINUX_PACKAGE_FORMATS): LinuxPackageFormat[] {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return [...linuxPackageFormats];
  const requested = trimmed.split(",").map(item => item.trim()).filter(Boolean);
  const selected: LinuxPackageFormat[] = [];
  for (const item of requested) {
    if (!(linuxPackageFormats as readonly string[]).includes(item)) {
      throw new Error(`不支持的 CODA_LINUX_PACKAGE_FORMATS：${item}（仅允许 deb、rpm、flatpak）`);
    }
    const format = item as LinuxPackageFormat;
    if (!selected.includes(format)) selected.push(format);
  }
  if (!selected.length) throw new Error("CODA_LINUX_PACKAGE_FORMATS 不能为空。");
  return selected;
}

const selectedFormats = resolveRequestedFormats();
const buildDeb = selectedFormats.includes("deb");
const buildRpm = selectedFormats.includes("rpm");
const buildFlatpak = selectedFormats.includes("flatpak");

function findExecutable(command: string): string | undefined {
  const pathEntries = (process.env.PATH ?? "").split(delimiter).filter(Boolean);
  for (const directory of pathEntries) {
    const candidate = join(directory, command);
    try {
      if (!statSync(candidate).isFile()) continue;
      accessSync(candidate, constants.X_OK);
      return candidate;
    } catch {
      // 忽略不存在或不可执行的候选路径。
    }
  }
  return undefined;
}

function runCommand(command: string, args: string[], options: { env?: NodeJS.ProcessEnv } = {}): Promise<void> {
  return new Promise((resolvePromise, reject) => {
    const child = spawn(command, args, { stdio: "inherit", env: options.env ?? process.env });
    child.on("error", reject);
    child.on("close", (code, signal) => {
      if (code === 0) resolvePromise();
      else reject(new Error(`${command} 执行失败（${signal ? `signal ${signal}` : `exit ${code ?? "unknown"}`}）`));
    });
  });
}

const stagedBinaryPaths = ["bin/launcher", "Resources/app/codaUpdate"] as const;

function ensureExecutablePermissions(appDir: string) {
  for (const relativePath of stagedBinaryPaths) {
    const binaryPath = join(appDir, relativePath);
    if (existsSync(binaryPath)) chmodSync(binaryPath, 0o755);
  }
}

function stripStagedBinaries(appDir: string) {
  ensureExecutablePermissions(appDir);
  const stripBin = findExecutable("strip");
  if (!stripBin) {
    console.warn("未检测到 strip 命令，跳过发布二进制符号剥离。");
    return;
  }
  for (const relativePath of stagedBinaryPaths) {
    const binaryPath = join(appDir, relativePath);
    if (!existsSync(binaryPath)) continue;
    try {
      const result = spawnSync(stripBin, ["--strip-unneeded", binaryPath], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      });
      if (result.error) throw result.error;
      if (result.status !== 0) {
        const detail = (result.stderr || result.stdout || "").trim() || `exit ${result.status ?? "unknown"}`;
        throw new Error(detail);
      }
      chmodSync(binaryPath, 0o755);
    } catch (error) {
      console.warn(`strip 剥离 ${relativePath} 失败，保留原二进制：${error instanceof Error ? error.message : String(error)}`);
    }
  }
}

function validateDesktopEntryFile(desktopFilePath: string) {
  const validator = findExecutable("desktop-file-validate");
  if (!validator) return;
  const result = spawnSync(validator, ["--no-warn-deprecated", desktopFilePath], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = `${result.stdout ?? ""}\n${result.stderr ?? ""}`.trim();
    throw new Error(`Desktop Entry 校验未通过（${desktopFilePath}）：${detail || `exit ${result.status ?? "unknown"}`}`);
  }
}

// 按 Debian Policy §5.6.20 统计数据包（不含顶层 DEBIAN 控制目录）安装后大小（单位 KiB，向上取整）。
function computeInstalledSizeKiB(rootDir: string): number {
  let totalBytes = 0;
  function walk(currentDir: string, isRoot: boolean) {
    for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
      if (isRoot && entry.name === "DEBIAN") continue;
      const fullPath = join(currentDir, entry.name);
      const info = lstatSync(fullPath);
      if (info.isDirectory()) {
        totalBytes += 1024;
        walk(fullPath, false);
      } else {
        totalBytes += info.size;
      }
    }
  }
  walk(rootDir, true);
  return Math.max(1, Math.ceil(totalBytes / 1024));
}

// 将只读挂载（如 selfBuild.ts 容器 `:ro`）或带口令的 GPG 密钥环复制到 0700 私有暂存目录，
// 避免 gpg-agent 因只读目录或无 TTY 无法解锁签名，且不改动宿主机原始 GNUPGHOME。
function prepareSigningGpgHome(tempRoot: string): string | undefined {
  if (!gpgKeyId) return undefined;
  const sourceDir = gpgHomeDir || process.env.GNUPGHOME?.trim() || (process.env.HOME ? join(process.env.HOME, ".gnupg") : "");
  if (!gpgHomeDir && !gpgPassphrase) return undefined;
  if (!sourceDir || !existsSync(sourceDir)) {
    throw new Error(`找不到 GPG 密钥目录：${sourceDir || "（未指定 CODA_LINUX_GPG_HOMEDIR）"}`);
  }
  const isolatedHome = join(tempRoot, "gnupg");
  mkdirSync(isolatedHome, { recursive: true, mode: 0o700 });
  chmodSync(isolatedHome, 0o700);
  function copyGpgEntries(src: string, dst: string) {
    mkdirSync(dst, { recursive: true, mode: 0o700 });
    chmodSync(dst, 0o700);
    for (const entry of readdirSync(src, { withFileTypes: true })) {
      if (entry.name.startsWith("S.") || entry.name.startsWith(".#lk")) continue;
      const srcPath = join(src, entry.name);
      const dstPath = join(dst, entry.name);
      const info = lstatSync(srcPath);
      if (info.isDirectory()) {
        copyGpgEntries(srcPath, dstPath);
      } else if (info.isFile()) {
        copyFileSync(srcPath, dstPath);
        chmodSync(dstPath, 0o600);
      }
    }
  }
  copyGpgEntries(sourceDir, isolatedHome);
  if (gpgPassphrase) {
    const passphrasePath = join(isolatedHome, ".passphrase");
    writeAtomicSync(passphrasePath, `${gpgPassphrase}\n`, { mode: 0o600 });
    chmodSync(passphrasePath, 0o600);
    const agentConfPath = join(isolatedHome, "gpg-agent.conf");
    const existingAgentConf = existsSync(agentConfPath) ? `${readFileSync(agentConfPath, "utf8").trimEnd()}\n` : "";
    if (!existingAgentConf.includes("allow-loopback-pinentry")) {
      writeAtomicSync(agentConfPath, `${existingAgentConf}allow-loopback-pinentry\n`, { mode: 0o600 });
      chmodSync(agentConfPath, 0o600);
    }
    const gpgConfPath = join(isolatedHome, "gpg.conf");
    const existingGpgConf = existsSync(gpgConfPath) ? `${readFileSync(gpgConfPath, "utf8").trimEnd()}\n` : "";
    writeAtomicSync(
      gpgConfPath,
      `${existingGpgConf}batch\npinentry-mode loopback\npassphrase-file ${passphrasePath}\n`,
      { mode: 0o600 },
    );
    chmodSync(gpgConfPath, 0o600);
  }
  return isolatedHome;
}

const requiredCommands = [
  ...(buildDeb ? ["dpkg-deb"] : []),
  ...(buildRpm ? ["rpmbuild", ...(gpgKeyId ? ["rpmsign"] : [])] : []),
  ...(buildFlatpak ? ["flatpak", "ldconfig"] : []),
];
for (const command of requiredCommands) {
  if (!findExecutable(command)) throw new Error(`Linux 打包缺少命令：${command}，请先按 docs/development.md 准备打包依赖。`);
}
mkdirSync(workRoot, { recursive: true });
const stagingDir = mkdtempSync(join(workRoot, "pkg-"));
const allOutputFiles = linuxInstallers(version, process.arch, profile.product);
const outputFileByFormat: Record<LinuxPackageFormat, string> = {
  deb: allOutputFiles[0]!,
  rpm: allOutputFiles[1]!,
  flatpak: allOutputFiles[2]!,
};
let signingGpgHome: string | undefined;

try {
  const manifestName = targetsForProduct(profile.product).linuxX64.manifest!;
  const manifest = await file(join(artifactDir, manifestName)).json();
  if (manifest.version !== profile.version) {
    throw new Error("构建产物版本不一致，请重新构建。");
  }

  signingGpgHome = (buildRpm || buildFlatpak) ? prepareSigningGpgHome(stagingDir) : undefined;

  const tarFile = join(stagingDir, "app.tar");
  const extractDir = join(stagingDir, "extracted");
  mkdirSync(extractDir, { recursive: true });
  const archive = await file(join(artifactDir, manifest.artifact.file)).arrayBuffer();
  await write(tarFile, Bun.zstdDecompressSync(archive));
  await $`tar -xf ${tarFile} -C ${extractDir}`;

  const entries = readdirSync(extractDir, { withFileTypes: true }).filter(entry => entry.isDirectory());
  const sourceAppDir = entries.length === 1 ? join(extractDir, entries[0]!.name) : extractDir;
  stripStagedBinaries(sourceAppDir);

  const nativeRoot = join(stagingDir, "native");
  const optDir = join(nativeRoot, "opt", optDirName);
  const binDir = join(nativeRoot, "usr/bin");
  const applicationsDir = join(nativeRoot, "usr/share/applications");
  const pixmapsDir = join(nativeRoot, "usr/share/pixmaps");
  const hicolorIconDir = join(nativeRoot, "usr/share/icons/hicolor/512x512/apps");
  const debRoot = join(stagingDir, "deb");
  const debianDir = join(debRoot, "DEBIAN");

  mkdirSync(optDir, { recursive: true });
  mkdirSync(binDir, { recursive: true });
  mkdirSync(applicationsDir, { recursive: true });
  mkdirSync(pixmapsDir, { recursive: true });
  mkdirSync(hicolorIconDir, { recursive: true });

  cpSync(sourceAppDir, optDir, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  // 统一规范化为标准 0755/0644 权限（清除构建机 umask 002 可能留下的 g+w 写位，同时防止 0600 导致非 root 启动 EACCES）。
  await runCommand("chmod", ["-R", "u+rwX,go+rX,go-w", nativeRoot]);
  ensureExecutablePermissions(optDir);
  const pixmapIconPath = join(pixmapsDir, `${pkgSlug}.png`);
  const hicolorIconPath = join(hicolorIconDir, `${pkgSlug}.png`);
  copyFileSync(resolve("apps/desktop/shell/assets/iconWhiteSquare.png"), pixmapIconPath);
  chmodSync(pixmapIconPath, 0o644);
  copyFileSync(resolve("brand/logo/web/icon512.png"), hicolorIconPath);
  chmodSync(hicolorIconPath, 0o644);

  const launcherScript = (format: "deb" | "rpm") => [
    "#!/usr/bin/env bash",
    "set -euo pipefail",
    `export CODA_LINUX_PACKAGE_FORMAT=${format}`,
    `exec /opt/${optDirName}/bin/launcher "$@"`,
    "",
  ].join("\n");
  const usrBinLauncher = join(binDir, pkgSlug);
  writeAtomicSync(usrBinLauncher, launcherScript("deb"), { mode: 0o755 });
  chmodSync(usrBinLauncher, 0o755);

  const desktopEntry = [
    "[Desktop Entry]",
    `Name=${profile.name}`,
    `Comment=${profile.name} AI 创作助手`,
    `Exec=/usr/bin/${pkgSlug} %u`,
    `Icon=${pkgSlug}`,
    "Terminal=false",
    "Type=Application",
    "Categories=Development;",
    "StartupNotify=true",
    ...(isBot ? ["MimeType=x-scheme-handler/coda;"] : []),
    `StartupWMClass=${pkgSlug}`,
    "",
  ].join("\n");
  const desktopPath = join(applicationsDir, `${pkgSlug}.desktop`);
  writeAtomicSync(desktopPath, desktopEntry, { mode: 0o644 });
  chmodSync(desktopPath, 0o644);
  validateDesktopEntryFile(desktopPath);

  if (buildDeb) {
    cpSync(nativeRoot, debRoot, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
    mkdirSync(debianDir, { recursive: true });
    chmodSync(debianDir, 0o755);
    const debArch = "amd64";
    const installedSizeKiB = computeInstalledSizeKiB(debRoot);
    const debRecommends = [
      "ffmpeg",
      "zenity",
      "fonts-noto-cjk",
      ...(isBot ? ["libpipewire-0.3-0t64 | libpipewire-0.3-0"] : []),
    ].join(", ");
    const controlContent = [
      `Package: ${pkgSlug}`,
      `Version: ${version}`,
      "Section: utils",
      "Priority: optional",
      `Architecture: ${debArch}`,
      `Installed-Size: ${installedSizeKiB}`,
      // ACT: 单实例锁（libdbus-1.so.3）、托盘与图标渲染库是桌面原生层的直接运行依赖，缺任一项应用启动即退出。
      "Depends: ca-certificates, libdbus-1-3, libgtk-3-0t64 | libgtk-3-0, libwebkit2gtk-4.1-0, libayatana-appindicator3-1 | libappindicator3-1, librsvg2-2, xdg-utils",
      // 界面字体栈在 Linux 上回退到 Noto Sans CJK；系统没有中文字体时中文全是方框（干净 Debian 容器实测），按推荐依赖随包安装。
      `Recommends: ${debRecommends}`,
      "Maintainer: Coda Bot <support@codabot.app>",
      "Homepage: https://codabot.app",
      `Description: ${profile.name} 桌面客户端`,
      "",
    ].join("\n");
    const controlPath = join(debianDir, "control");
    writeAtomicSync(controlPath, controlContent, { mode: 0o644 });
    chmodSync(controlPath, 0o644);

    const debPostinst = [
      "#!/bin/sh",
      "set -e",
      "if [ \"${1:-}\" = \"configure\" ] || [ \"${1:-}\" = \"abort-upgrade\" ] || [ \"${1:-}\" = \"abort-deconfigure\" ] || [ \"${1:-}\" = \"abort-remove\" ]; then",
      "  if command -v update-desktop-database >/dev/null 2>&1; then",
      "    update-desktop-database -q /usr/share/applications || true",
      "  fi",
      "  if command -v gtk-update-icon-cache >/dev/null 2>&1; then",
      "    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true",
      "  fi",
      "fi",
      "",
    ].join("\n");
    const postinstPath = join(debianDir, "postinst");
    writeAtomicSync(postinstPath, debPostinst, { mode: 0o755 });
    chmodSync(postinstPath, 0o755);

    const debPostrm = [
      "#!/bin/sh",
      "set -e",
      "if [ \"${1:-}\" = \"remove\" ] || [ \"${1:-}\" = \"disappear\" ]; then",
      "  if command -v update-desktop-database >/dev/null 2>&1; then",
      "    update-desktop-database -q /usr/share/applications || true",
      "  fi",
      "  if command -v gtk-update-icon-cache >/dev/null 2>&1; then",
      "    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true",
      "  fi",
      "fi",
      "",
    ].join("\n");
    const postrmPath = join(debianDir, "postrm");
    writeAtomicSync(postrmPath, debPostrm, { mode: 0o755 });
    chmodSync(postrmPath, 0o755);
  }

  // deb、rpm、flatpak 三种包读写的目录互不重叠（deb 用上面复制出的 debRoot，rpm 用 nativeRoot，flatpak 用 sourceAppDir），
  // 同时打包：rpm 的压缩与 flatpak 的导出、单文件包压缩并行后总时长约等于最慢的 flatpak。
  if (buildRpm) {
    writeAtomicSync(usrBinLauncher, launcherScript("rpm"), { mode: 0o755 });
    chmodSync(usrBinLauncher, 0o755);
  }
  const tasks: Promise<unknown>[] = [];
  if (buildDeb) {
    tasks.push(runCommand("dpkg-deb", ["--build", "--root-owner-group", debRoot, join(stagingDir, outputFileByFormat.deb)]));
  }
  if (buildRpm) {
    tasks.push(packageRpm(nativeRoot, join(stagingDir, outputFileByFormat.rpm)));
  }
  if (buildFlatpak) {
    tasks.push(packageFlatpak(sourceAppDir, desktopEntry, join(stagingDir, outputFileByFormat.flatpak)));
  }
  const packaged = await Promise.allSettled(tasks);
  // 任一失败都等其余结束再抛出，不在子进程仍在写暂存目录时清理它。
  for (const result of packaged) if (result.status === "rejected") throw result.reason;
  for (const format of selectedFormats) {
    const name = outputFileByFormat[format];
    copyFileSync(join(stagingDir, name), join(artifactDir, name));
    console.log(`Linux 安装包：${join(artifactDir, name)}`);
  }
} finally {
  if (signingGpgHome) {
    const gpgconfBin = findExecutable("gpgconf");
    if (gpgconfBin) {
      spawnSync(gpgconfBin, ["--homedir", signingGpgHome, "--kill", "gpg-agent"], { stdio: "ignore" });
    }
  }
  if (dirname(realpathSync(stagingDir)) !== realpathSync(workRoot)) {
    throw new Error("拒绝清理暂存目录以外的路径。");
  }
  rmSync(stagingDir, { recursive: true, force: true });
}

async function packageRpm(nativeRoot: string, outputFile: string) {
  const rpmDir = join(stagingDir, "rpm");
  for (const directory of ["BUILD", "BUILDROOT", "RPMS", "SOURCES", "SPECS", "SRPMS"]) {
    mkdirSync(join(rpmDir, directory), { recursive: true });
  }
  const rpmVersion = version.replace("-dev.", "~0.dev.").replace("-", "~");
  const specPath = join(rpmDir, `SPECS/${optDirName}.spec`);
  writeAtomicSync(specPath, [
    "%global debug_package %{nil}",
    "%global __os_install_post %{nil}",
    "%global _build_id_links none",
    "%global source_date_epoch_from_changelog 0",
    `Name: ${pkgSlug}`,
    `Version: ${rpmVersion}`,
    "Release: 1",
    `Summary: ${profile.name} 桌面客户端`,
    "License: MIT",
    "URL: https://codabot.app",
    `BuildArch: ${packageArch}`,
    // ACT: /opt/<appDir> 为自包含应用目录，关闭自动依赖与提供扫描，避免将内置扩展或私有库误推导为系统依赖（如裸 libc.so()(64bit)）。
    "AutoReqProv: no",
    `Source0: ${optDirName}.tar`,
    "Requires: /bin/bash, ca-certificates, hicolor-icon-theme, xdg-utils",
    "Requires: libgtk-3.so.0()(64bit), libwebkit2gtk-4.1.so.0()(64bit)",
    "Requires: librsvg-2.so.2()(64bit), libdbus-1.so.3()(64bit)",
    "Requires: (libayatana-appindicator3.so.1()(64bit) or libappindicator3.so.1()(64bit))",
    "Recommends: (ffmpeg or ffmpeg-free), zenity",
    "Recommends: (google-noto-sans-cjk-vf-fonts or google-noto-sans-cjk-sc-fonts or google-noto-cjk-fonts or google-noto-sans-cjk-fonts)",
    ...(isBot ? ["Recommends: libpipewire-0.3.so.0()(64bit)"] : []),
    "",
    "%description",
    `${profile.name} 桌面客户端`,
    "",
    "%prep",
    "%build",
    "%install",
    "mkdir -p \"%{buildroot}\"",
    "tar -xf \"%{SOURCE0}\" -C \"%{buildroot}\"",
    "",
    "%files",
    "%defattr(-,root,root,-)",
    `/opt/${optDirName}`,
    `%attr(0755,root,root) /usr/bin/${pkgSlug}`,
    `%attr(0644,root,root) /usr/share/applications/${pkgSlug}.desktop`,
    `%attr(0644,root,root) /usr/share/pixmaps/${pkgSlug}.png`,
    `%attr(0644,root,root) /usr/share/icons/hicolor/512x512/apps/${pkgSlug}.png`,
    "",
    "%post",
    "if command -v update-desktop-database >/dev/null 2>&1; then",
    "  update-desktop-database -q /usr/share/applications || :",
    "fi",
    "if command -v gtk-update-icon-cache >/dev/null 2>&1; then",
    "  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || :",
    "fi",
    "",
    "%postun",
    "if [ \"${1:-0}\" -eq 0 ]; then",
    "  if command -v update-desktop-database >/dev/null 2>&1; then",
    "    update-desktop-database -q /usr/share/applications || :",
    "  fi",
    "  if command -v gtk-update-icon-cache >/dev/null 2>&1; then",
    "    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || :",
    "  fi",
    "fi",
    "",
  ].join("\n"));
  await $`tar -cf ${join(rpmDir, `SOURCES/${optDirName}.tar`)} -C ${nativeRoot} .`;
  // spec 没有 BuildRequires：--nodeps 跳过构建依赖检查，非 root 构建（发布容器以构建机账号运行）时不去打开系统 rpmdb。
  await runCommand("rpmbuild", ["-bb", "--nodeps", "--target", packageArch, "--define", `_topdir ${rpmDir}`, specPath]);
  copyFileSync(join(rpmDir, "RPMS", packageArch, `${pkgSlug}-${rpmVersion}-1.${packageArch}.rpm`), outputFile);
  if (gpgKeyId) {
    const effectiveGpgHome = signingGpgHome || gpgHomeDir;
    const signArgs = [
      "--addsign",
      "--define", `_gpg_name ${gpgKeyId}`,
      ...(effectiveGpgHome ? ["--define", `_gpg_path ${effectiveGpgHome}`] : []),
      outputFile,
    ];
    await runCommand("rpmsign", signArgs, {
      env: effectiveGpgHome ? { ...process.env, GNUPGHOME: effectiveGpgHome } : process.env,
    });
  } else {
    console.warn("未设置 CODA_LINUX_GPG_KEY_ID，本次 RPM 未做 GPG 签名（本地测试可使用 dnf install --nogpgcheck，正式分发请配置 CODA_LINUX_GPG_KEY_ID）。");
  }
}

async function packageFlatpak(sourceAppDir: string, desktopEntry: string, outputFile: string) {
  const appId = flatpakAppId;
  const runtimeVersion = "49";
  const flatpakDir = join(stagingDir, "flatpak");
  const filesDir = join(flatpakDir, "files");
  const libraryDir = join(filesDir, "lib");
  const iconDir = join(filesDir, "share/icons/hicolor/512x512/apps");
  for (const directory of ["bin", "lib", optDirName, "share/applications", "share/licenses"]) {
    mkdirSync(join(filesDir, directory), { recursive: true });
  }
  mkdirSync(iconDir, { recursive: true });
  mkdirSync(join(flatpakDir, "var"), { recursive: true });
  cpSync(sourceAppDir, join(filesDir, optDirName), { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  const libraryCache = (await $`ldconfig -p`.text()).split("\n");
  const bundledLibraries = [
    {
      so: "libayatana-appindicator3.so.1",
      debPkg: "libayatana-appindicator3-1",
      rpmLicenseDirs: ["libayatana-appindicator-gtk3"],
    },
    {
      so: "libayatana-indicator3.so.7",
      debPkg: "libayatana-indicator3-7",
      rpmLicenseDirs: ["libayatana-indicator-gtk3"],
    },
    {
      so: "libayatana-ido3-0.4.so.0",
      debPkg: "libayatana-ido3-0.4-0",
      rpmLicenseDirs: ["libayatana-ido-gtk3"],
    },
    {
      so: "libdbusmenu-gtk3.so.4",
      debPkg: "libdbusmenu-gtk3-4",
      rpmLicenseDirs: ["libdbusmenu-gtk3", "libdbusmenu"],
    },
    {
      so: "libdbusmenu-glib.so.4",
      debPkg: "libdbusmenu-glib4",
      rpmLicenseDirs: ["libdbusmenu"],
    },
  ] as const;
  for (const item of bundledLibraries) {
    const libraryPath = libraryCache
      .find(line => line.trim().startsWith(`${item.so} `) && (line.includes("/x86_64-linux-gnu/") || line.includes("x86-64")))
      ?.split("=>")[1]
      ?.trim();
    if (!libraryPath) throw new Error(`Flatpak 打包缺少运行库：${item.so}，请先安装 libayatana-appindicator3-1 / libayatana-appindicator-gtk3。`);
    copyFileSync(libraryPath, join(libraryDir, item.so));

    const licenseDir = join(filesDir, "share/licenses", item.debPkg);
    mkdirSync(licenseDir, { recursive: true });
    const debCopyright = join("/usr/share/doc", item.debPkg, "copyright");
    if (existsSync(debCopyright)) {
      copyFileSync(debCopyright, join(licenseDir, "copyright"));
    } else {
      let copied = false;
      for (const rpmDirName of item.rpmLicenseDirs) {
        const candidateDir = join("/usr/share/licenses", rpmDirName);
        if (!existsSync(candidateDir)) continue;
        const licenseFiles = readdirSync(candidateDir).filter(name => /^(COPYING|LICENSE)/i.test(name));
        if (licenseFiles.length) {
          copyFileSync(join(candidateDir, licenseFiles[0]!), join(licenseDir, "copyright"));
          copied = true;
          break;
        }
      }
      if (!copied) {
        throw new Error(`Flatpak 打包缺少运行库许可证文件：${item.debPkg}`);
      }
    }
  }
  const metadataPath = join(flatpakDir, "metadata");
  writeAtomicSync(metadataPath, [
    "[Application]",
    `name=${appId}`,
    `runtime=org.gnome.Platform/${packageArch}/${runtimeVersion}`,
    `sdk=org.gnome.Sdk/${packageArch}/${runtimeVersion}`,
    "",
  ].join("\n"), { mode: 0o644 });
  chmodSync(metadataPath, 0o644);
  const flatpakLauncherPath = join(filesDir, `bin/${pkgSlug}`);
  writeAtomicSync(flatpakLauncherPath, [
    "#!/bin/sh",
    "export CODA_LINUX_PACKAGE_FORMAT=flatpak",
    "export LD_LIBRARY_PATH=\"/app/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}\"",
    `exec /app/${optDirName}/bin/launcher "$@"`,
    "",
  ].join("\n"), { mode: 0o755 });
  chmodSync(flatpakLauncherPath, 0o755);
  const flatpakDesktopPath = join(filesDir, "share/applications", `${appId}.desktop`);
  writeAtomicSync(
    flatpakDesktopPath,
    desktopEntry
      .replace(`Exec=/usr/bin/${pkgSlug} `, `Exec=${pkgSlug} `)
      .replace(`\nIcon=${pkgSlug}\n`, `\nIcon=${appId}\n`)
      .replace(`\nStartupWMClass=${pkgSlug}\n`, `\nStartupWMClass=${appId}\n`),
    { mode: 0o644 },
  );
  chmodSync(flatpakDesktopPath, 0o644);
  validateDesktopEntryFile(flatpakDesktopPath);
  const flatpakIconPath = join(iconDir, `${appId}.png`);
  copyFileSync(resolve("brand/logo/web/icon512.png"), flatpakIconPath);
  chmodSync(flatpakIconPath, 0o644);
  await runCommand("chmod", ["-R", "u+rwX,go+rX,go-w", filesDir]);
  ensureExecutablePermissions(join(filesDir, optDirName));
  chmodSync(flatpakLauncherPath, 0o755);

  const singleInstanceName = `${profile.identifier}.SingleInstance`;
  const legacySingleInstanceName = `org.${profile.identifier.replace(/[.-]/g, "_")}.SingleInstance`;
  await runCommand("flatpak", [
    "build-finish",
    "--no-inherit-permissions",
    `--command=${pkgSlug}`,
    "--share=ipc",
    "--share=network",
    "--socket=x11",
    "--socket=wayland",
    "--socket=pulseaudio",
    "--device=dri",
    "--filesystem=host",
    "--talk-name=org.kde.StatusNotifierWatcher",
    "--talk-name=org.freedesktop.portal.Flatpak",
    "--talk-name=org.freedesktop.portal.Background",
    "--talk-name=org.freedesktop.secrets",
    `--own-name=${singleInstanceName}`,
    `--own-name=${legacySingleInstanceName}`,
    flatpakDir,
  ]);
  const repoDir = join(stagingDir, "flatpakRepo");
  const effectiveGpgHome = signingGpgHome || gpgHomeDir;
  await runCommand("flatpak", [
    "build-export",
    "--disable-sandbox",
    `--arch=${packageArch}`,
    ...(gpgKeyId ? [`--gpg-sign=${gpgKeyId}`] : []),
    ...(gpgKeyId && effectiveGpgHome ? [`--gpg-homedir=${effectiveGpgHome}`] : []),
    repoDir,
    flatpakDir,
    "stable",
  ], {
    env: gpgKeyId && effectiveGpgHome ? { ...process.env, GNUPGHOME: effectiveGpgHome } : process.env,
  });
  await runCommand("flatpak", [
    "build-bundle",
    `--arch=${packageArch}`,
    "--runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo",
    repoDir,
    outputFile,
    appId,
    "stable",
  ]);
}

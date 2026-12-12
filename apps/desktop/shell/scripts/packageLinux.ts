import { $ } from "bun";
import { chmodSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { file, write } from "@coda/file/bun";
import { dirname, join, resolve } from "node:path";
import desktopConfig from "./desktopConfig";
import { linuxInstallers, parseVersion, targetsForProduct, tauriStage } from "./releaseShared";

if (process.platform !== "linux" || process.arch !== "x64") {
  throw new Error("Linux 桌面打包需要 Linux x64 环境。");
}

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
for (const command of ["dpkg-deb", "rpmbuild", "flatpak", "ldconfig"]) {
  if (!Bun.which(command)) throw new Error(`Linux 打包缺少命令：${command}，请先按 docs/development.md 准备打包依赖。`);
}
mkdirSync(workRoot, { recursive: true });
const stagingDir = mkdtempSync(join(workRoot, "pkg-"));
const outputFiles = linuxInstallers(version, process.arch, profile.product);

try {
  const manifestName = targetsForProduct(profile.product).linuxX64.manifest!;
  const manifest = await file(join(artifactDir, manifestName)).json();
  if (manifest.version !== profile.version) {
    throw new Error("构建产物版本不一致，请重新构建。");
  }

  const tarFile = join(stagingDir, "app.tar");
  const extractDir = join(stagingDir, "extracted");
  mkdirSync(extractDir, { recursive: true });
  const archive = await file(join(artifactDir, manifest.artifact.file)).arrayBuffer();
  await write(tarFile, Bun.zstdDecompressSync(archive));
  await $`tar -xf ${tarFile} -C ${extractDir}`;

  const entries = readdirSync(extractDir, { withFileTypes: true }).filter(entry => entry.isDirectory());
  const sourceAppDir = entries.length === 1 ? join(extractDir, entries[0]!.name) : extractDir;

  const nativeRoot = join(stagingDir, "native");
  const optDir = join(nativeRoot, "opt", optDirName);
  const binDir = join(nativeRoot, "usr/bin");
  const applicationsDir = join(nativeRoot, "usr/share/applications");
  const pixmapsDir = join(nativeRoot, "usr/share/pixmaps");
  const debRoot = join(stagingDir, "deb");
  const debianDir = join(debRoot, "DEBIAN");

  mkdirSync(optDir, { recursive: true });
  mkdirSync(binDir, { recursive: true });
  mkdirSync(applicationsDir, { recursive: true });
  mkdirSync(pixmapsDir, { recursive: true });

  cpSync(sourceAppDir, optDir, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  // 确保 /opt/<appDir> 下全部资源与可执行文件对普通用户可读/可执行（避免 writeAtomic 0600 导致非 root 启动 EACCES）。
  await $`chmod -R a+rX ${optDir}`;
  copyFileSync(resolve("apps/desktop/shell/assets/iconWhiteSquare.png"), join(pixmapsDir, `${pkgSlug}.png`));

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
    "Categories=Utility;Development;",
    ...(isBot ? ["MimeType=x-scheme-handler/coda;"] : []),
    `StartupWMClass=${profile.slug}`,
    "",
  ].join("\n");
  writeAtomicSync(join(applicationsDir, `${pkgSlug}.desktop`), desktopEntry, { mode: 0o644 });

  cpSync(nativeRoot, debRoot, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  mkdirSync(debianDir, { recursive: true });
  const debArch = "amd64";
  const controlContent = [
    `Package: ${pkgSlug}`,
    `Version: ${version}`,
    "Section: utils",
    "Priority: optional",
    `Architecture: ${debArch}`,
    // ACT: 托盘与图标渲染库是 桌面原生层的硬依赖，缺任一项应用启动即退出（干净 Debian 容器实测）。
    `Depends: libgtk-3-0, libwebkit2gtk-4.1-0, libayatana-appindicator3-1, librsvg2-2, xdg-utils`,
    // 界面字体栈在 Linux 上回退到 Noto Sans CJK；系统没有中文字体时中文全是方框（干净 Debian 容器实测），按推荐依赖随包安装。
    "Recommends: ffmpeg, zenity, fonts-noto-cjk",
    "Maintainer: Coda Bot <support@codabot.app>",
    `Description: ${profile.name} 桌面客户端`,
    "",
  ].join("\n");
  writeAtomicSync(join(debianDir, "control"), controlContent, { mode: 0o644 });

  const postinstContent = [
    "#!/bin/sh",
    "set -e",
    "if command -v update-desktop-database >/dev/null 2>&1; then",
    "  update-desktop-database -q /usr/share/applications || true",
    "fi",
    "",
  ].join("\n");
  const postinstPath = join(debianDir, "postinst");
  writeAtomicSync(postinstPath, postinstContent, { mode: 0o755 });
  chmodSync(postinstPath, 0o755);

  // deb、rpm、flatpak 三种包读写的目录互不重叠（deb 用上面复制出的 debRoot，rpm 用 nativeRoot，flatpak 用 sourceAppDir），
  // 同时打包：rpm 的 gzip 与 flatpak 的导出、单文件包压缩都是单线程，并行后总时长约等于最慢的 flatpak（实测 3 分钟降到约 2 分 15 秒）。
  writeAtomicSync(usrBinLauncher, launcherScript("rpm"), { mode: 0o755 });
  const packaged = await Promise.allSettled([
    $`dpkg-deb --build --root-owner-group ${debRoot} ${join(stagingDir, outputFiles[0]!)}`,
    packageRpm(nativeRoot, join(stagingDir, outputFiles[1]!)),
    packageFlatpak(sourceAppDir, desktopEntry, join(stagingDir, outputFiles[2]!)),
  ]);
  // 任一失败都等其余结束再抛出，不在子进程仍在写暂存目录时清理它。
  for (const result of packaged) if (result.status === "rejected") throw result.reason;
  for (const name of outputFiles) {
    copyFileSync(join(stagingDir, name), join(artifactDir, name));
    console.log(`Linux 安装包：${join(artifactDir, name)}`);
  }
} finally {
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
    "Requires: /bin/bash, xdg-utils",
    "Requires: libgtk-3.so.0()(64bit), libwebkit2gtk-4.1.so.0()(64bit)",
    "Requires: libayatana-appindicator3.so.1()(64bit), librsvg-2.so.2()(64bit)",
    "Recommends: ffmpeg, zenity",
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
    `/usr/bin/${pkgSlug}`,
    `/usr/share/applications/${pkgSlug}.desktop`,
    `/usr/share/pixmaps/${pkgSlug}.png`,
    "",
    "%post",
    "if command -v update-desktop-database >/dev/null 2>&1; then",
    "  update-desktop-database -q /usr/share/applications || :",
    "fi",
    "",
    "%postun",
    "if command -v update-desktop-database >/dev/null 2>&1; then",
    "  update-desktop-database -q /usr/share/applications || :",
    "fi",
    "",
  ].join("\n"));
  await $`tar -cf ${join(rpmDir, `SOURCES/${optDirName}.tar`)} -C ${nativeRoot} .`;
  // spec 没有 BuildRequires：--nodeps 跳过构建依赖检查，非 root 构建（发布容器以构建机账号运行）时不去打开系统 rpmdb。
  await $`rpmbuild -bb --nodeps --target ${packageArch} --define ${`_topdir ${rpmDir}`} ${specPath}`;
  copyFileSync(join(rpmDir, "RPMS", packageArch, `${pkgSlug}-${rpmVersion}-1.${packageArch}.rpm`), outputFile);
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
  await $`chmod -R a+rX ${join(filesDir, optDirName)}`;
  const libraryCache = (await $`ldconfig -p`.text()).split("\n");
  const libraryArchitecture = "x86_64-linux-gnu";
  for (const library of [
    "libayatana-appindicator3.so.1", "libayatana-indicator3.so.7", "libayatana-ido3-0.4.so.0",
    "libdbusmenu-gtk3.so.4", "libdbusmenu-glib.so.4",
  ]) {
    const libraryPath = libraryCache.find(line => line.trim().startsWith(`${library} `) && line.includes(`/${libraryArchitecture}/`))?.split("=>")[1]?.trim();
    if (!libraryPath) throw new Error(`Flatpak 打包缺少运行库：${library}，请先安装 libayatana-appindicator3-1。`);
    copyFileSync(libraryPath, join(libraryDir, library));
  }
  for (const dependency of ["libayatana-appindicator3-1", "libayatana-indicator3-7", "libayatana-ido3-0.4-0", "libdbusmenu-gtk3-4", "libdbusmenu-glib4"]) {
    const licenseDir = join(filesDir, "share/licenses", dependency);
    mkdirSync(licenseDir, { recursive: true });
    copyFileSync(join("/usr/share/doc", dependency, "copyright"), join(licenseDir, "copyright"));
  }
  writeAtomicSync(join(flatpakDir, "metadata"), [
    "[Application]",
    `name=${appId}`,
    `runtime=org.gnome.Platform/${packageArch}/${runtimeVersion}`,
    `sdk=org.gnome.Sdk/${packageArch}/${runtimeVersion}`,
    "",
  ].join("\n"));
  writeAtomicSync(join(filesDir, `bin/${pkgSlug}`), [
    "#!/bin/sh",
    "export CODA_LINUX_PACKAGE_FORMAT=flatpak",
    "export LD_LIBRARY_PATH=\"/app/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}\"",
    `exec /app/${optDirName}/bin/launcher "$@"`,
    "",
  ].join("\n"), { mode: 0o755 });
  writeAtomicSync(join(filesDir, "share/applications", `${appId}.desktop`),
    desktopEntry.replace(`Exec=/usr/bin/${pkgSlug}`, `Exec=${pkgSlug}`).replace(`Icon=${pkgSlug}`, `Icon=${appId}`));
  copyFileSync(resolve("brand/logo/web/icon512.png"), join(iconDir, `${appId}.png`));
  await $`flatpak build-finish --no-inherit-permissions --command=${pkgSlug} --share=ipc --share=network --socket=x11 --socket=wayland --socket=pulseaudio --device=dri --filesystem=host --talk-name=org.kde.StatusNotifierWatcher --talk-name=org.freedesktop.portal.Flatpak ${flatpakDir}`;
  const repoDir = join(stagingDir, "flatpakRepo");
  await $`flatpak build-export --disable-sandbox --arch=${packageArch} ${repoDir} ${flatpakDir} stable`;
  await $`flatpak build-bundle --arch=${packageArch} --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo ${repoDir} ${outputFile} ${appId} stable`;
}

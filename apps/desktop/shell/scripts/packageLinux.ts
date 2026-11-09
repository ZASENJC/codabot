import { $ } from "bun";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { file, write } from "@coda/file/bun";
import { dirname, join, resolve } from "node:path";
import desktopConfig from "../../../../electrobun.config";

if (process.platform !== "linux" || (process.arch !== "x64" && process.arch !== "arm64")) {
  throw new Error("Linux 桌面打包需要 Linux x64 或 arm64 环境。");
}

const projectDir = realpathSync(resolve(import.meta.dirname, "../../../.."));
process.chdir(projectDir);

const artifactDir = resolve(desktopConfig.build.artifactFolder);
const workRoot = resolve("build/desktop/linuxDeb");
mkdirSync(workRoot, { recursive: true });
const stagingDir = mkdtempSync(join(workRoot, "pkg-"));
const outputFile = join(artifactDir, `coda-${desktopConfig.app.version}-linux-${process.arch}.deb`);

try {
  const manifestName = `stable-linux-${process.arch}-update.json`;
  const manifest = await file(join(artifactDir, manifestName)).json();
  if (manifest.version !== desktopConfig.app.version) {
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

  const debRoot = join(stagingDir, "root");
  const optDir = join(debRoot, "opt/codaBot");
  const binDir = join(debRoot, "usr/bin");
  const applicationsDir = join(debRoot, "usr/share/applications");
  const pixmapsDir = join(debRoot, "usr/share/pixmaps");
  const debianDir = join(debRoot, "DEBIAN");

  mkdirSync(optDir, { recursive: true });
  mkdirSync(binDir, { recursive: true });
  mkdirSync(applicationsDir, { recursive: true });
  mkdirSync(pixmapsDir, { recursive: true });
  mkdirSync(debianDir, { recursive: true });

  await $`cp -a ${sourceAppDir}/. ${optDir}/`;
  copyFileSync(resolve("apps/desktop/shell/assets/iconWhiteSquare.png"), join(pixmapsDir, "coda-bot.png"));

  const launcherScript = [
    "#!/usr/bin/env bash",
    "set -euo pipefail",
    "exec /opt/codaBot/bin/launcher \"$@\"",
    "",
  ].join("\n");
  const usrBinLauncher = join(binDir, "coda-bot");
  writeAtomicSync(usrBinLauncher, launcherScript, { mode: 0o755 });
  chmodSync(usrBinLauncher, 0o755);

  const desktopEntry = [
    "[Desktop Entry]",
    "Name=Coda Bot",
    "Comment=Coda Bot AI 创作助手",
    "Exec=/usr/bin/coda-bot %u",
    "Icon=coda-bot",
    "Terminal=false",
    "Type=Application",
    "Categories=Utility;Development;",
    "MimeType=x-scheme-handler/coda;",
    "StartupWMClass=coda",
    "",
  ].join("\n");
  writeAtomicSync(join(applicationsDir, "coda-bot.desktop"), desktopEntry, { mode: 0o644 });

  const debArch = process.arch === "arm64" ? "arm64" : "amd64";
  const controlContent = [
    "Package: coda-bot",
    `Version: ${desktopConfig.app.version}`,
    "Section: utils",
    "Priority: optional",
    `Architecture: ${debArch}`,
    // ACT: 托盘与图标渲染库是 Electrobun 原生层的硬依赖，缺任一项应用启动即退出（干净 Debian 容器实测）。
    "Depends: libgtk-3-0, libwebkit2gtk-4.1-0 | libwebkit2gtk-4.0-37, libayatana-appindicator3-1, librsvg2-2, xdg-utils",
    "Recommends: ffmpeg, zenity",
    "Maintainer: Coda Bot <support@codabot.app>",
    "Description: Coda Bot AI 创作助手桌面客户端",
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

  await $`dpkg-deb --build --root-owner-group ${debRoot} ${outputFile}`;
  console.log(`Linux DEB 安装包：${outputFile}`);
} finally {
  if (dirname(realpathSync(stagingDir)) !== realpathSync(workRoot)) {
    throw new Error("拒绝清理暂存目录以外的路径。");
  }
  rmSync(stagingDir, { recursive: true, force: true });
}

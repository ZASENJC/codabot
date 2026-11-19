import { dlopen, FFIType } from "bun:ffi";
import { existsSync, mkdirSync, writeAtomicSync } from "@coda/file";
import { execFile } from "node:child_process";
import { homedir } from "node:os";
import { isAbsolute, posix } from "node:path";
import { promisify } from "node:util";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import type { BrowserWindow, Updater } from "electrobun/main";
import { resolveInstalledChannelRootForPlatform, type LocalUpdateInfo } from "../../../../../.hutch/devkit/api/sdks/main/core/Updater";
import createMacArchiveVerifier from "../update/macArchive";

const execFileAsync = promisify(execFile);
const isFlatpak = process.env.FLATPAK_ID === "app.codabot.Coda";
const defaultLinuxUpdateInfo: LocalUpdateInfo = {
  identifier: "local.coda.desktop",
  channel: "stable",
  version: "0.0.0",
  hash: "0",
  baseUrl: "",
  name: "CodaBot",
};

// 官网当前只提供 Linux x64 安装包；其他架构转到发行页自行选择匹配包，不能误下 x64。
export const linuxInstallerUrl = process.arch === "x64"
  ? `https://codabot.app/download/linuxX64${isFlatpak || process.env.CODA_LINUX_PACKAGE_FORMAT === "flatpak"
    ? "?format=flatpak"
    : process.env.CODA_LINUX_PACKAGE_FORMAT === "rpm" ? "?format=rpm" : ""}`
  : "https://github.com/ZASENJC/codabot/releases";

export async function restoreLinuxInstallRegistration(launcherPath: string, iconPath: string) {
  if (isFlatpak) return;
  const applicationsDir = posix.join(resolveLinuxAppDataDir(), "applications");
  const desktopEntryPath = posix.join(applicationsDir, "coda-bot.desktop");
  if (!existsSync(launcherPath) || existsSync("/usr/share/applications/coda-bot.desktop") || existsSync(desktopEntryPath)) return;
  mkdirSync(applicationsDir, { recursive: true });
  writeAtomicSync(desktopEntryPath, [
    "[Desktop Entry]",
    "Name=Coda Bot",
    "Comment=Coda Bot AI 创作助手",
    `Exec="${launcherPath}" %u`,
    `Icon=${iconPath}`,
    "Terminal=false",
    "Type=Application",
    "Categories=Utility;Development;",
    "MimeType=x-scheme-handler/coda;",
    "StartupWMClass=coda",
    "",
  ].join("\n"), { mode: 0o644 });
  await execFileAsync("xdg-mime", ["default", "coda-bot.desktop", "x-scheme-handler/coda"]).catch(() => {});
}

export function resolveLinuxAppDataDir(xdgDataHome = process.env.XDG_DATA_HOME, homeDirectory = homedir()) {
  if (xdgDataHome && isAbsolute(xdgDataHome)) {
    const normalized = posix.resolve(xdgDataHome);
    if (normalized !== "/") return normalized;
  }
  return posix.join(homeDirectory, ".local", "share");
}

// SDK 要求可执行文件位于 <appData>/<identifier>/<channel>/app/bin/ 下；deb 等系统级安装位于 /opt/codaBot，无法原地更新。
export function canLinuxUpdateInPlace(
  infoOrExecutablePath: Partial<LocalUpdateInfo> | string = defaultLinuxUpdateInfo,
  executablePath = process.execPath,
  appDataRoot = resolveLinuxAppDataDir(),
) {
  const info: LocalUpdateInfo = typeof infoOrExecutablePath === "string"
    ? defaultLinuxUpdateInfo
    : { ...defaultLinuxUpdateInfo, ...infoOrExecutablePath };
  const targetExecutablePath = typeof infoOrExecutablePath === "string" ? infoOrExecutablePath : executablePath;
  try {
    resolveInstalledChannelRootForPlatform(info, "linux", targetExecutablePath, appDataRoot);
    return true;
  } catch {
    return false;
  }
}

export function createLinuxUpdater(
  updater: typeof Updater,
  info?: Partial<LocalUpdateInfo>,
  executablePath = process.execPath,
  appDataRoot = resolveLinuxAppDataDir(),
): DesktopRuntime["updater"] {
  if (canLinuxUpdateInPlace(info, executablePath, appDataRoot)) {
    return { ...updater, verifyPrepared: createMacArchiveVerifier(updater) };
  }
  return {
    getLocalInfo: () => updater.getLocalInfo(),
    updateInfo: () => updater.updateInfo(),
    checkForUpdate: () => updater.checkForUpdate(),
    manualUpdate: true,
    downloadUrl: linuxInstallerUrl,
  };
}

export function configureLinuxMainWindow(mainWindow: BrowserWindow, minWidth: number, minHeight: number) {
  const ptr = mainWindow.ptr;
  if (!ptr) return;
  try {
    const gtk = dlopen("libgtk-3.so.0", {
      gtk_widget_set_size_request: { args: [FFIType.ptr, FFIType.i32, FFIType.i32], returns: FFIType.void },
    });
    gtk.symbols.gtk_widget_set_size_request(ptr, minWidth, minHeight);
  } catch {
    // 非 GTK 渲染回退到通用 resize 钳制。
  }
}

// 系统混音抓取：PulseAudio / PipeWire 的默认输出 monitor 源，固定 48k 单声道 float32，没有采样率头。两者都没有时不提供律动。
export function linuxMusicCapture() {
  const sampleRate = 48000;
  const parec = Bun.which("parec");
  if (parec) return { command: parec, args: ["--device=@DEFAULT_MONITOR@", "--format=float32le", "--channels=1", `--rate=${sampleRate}`, "--raw", "--latency-msec=30"], sampleRate };
  const pwRecord = Bun.which("pw-record");
  if (pwRecord) return { command: pwRecord, args: ["-P", "{ stream.capture.sink=true }", "--format", "f32", "--channels", "1", "--rate", String(sampleRate), "-"], sampleRate };
  return undefined;
}

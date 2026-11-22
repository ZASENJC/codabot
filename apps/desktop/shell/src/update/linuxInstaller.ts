// 手動更新保持安裝時選用的格式，不讓 RPM / Flatpak 使用者誤下 DEB。
export const linuxInstallerUrl = process.arch === "x64"
  ? `https://codabot.app/download/linuxX64${process.env.FLATPAK_ID === "app.codabot.Coda" || process.env.CODA_LINUX_PACKAGE_FORMAT === "flatpak"
    ? "?format=flatpak"
    : process.env.CODA_LINUX_PACKAGE_FORMAT === "rpm" ? "?format=rpm" : ""}`
  : "https://github.com/ZASENJC/codabot/releases";

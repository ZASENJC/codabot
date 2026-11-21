import type { ElectrobunConfig } from "./.hutch/devkit/api/config/ElectrobunConfig";
import packageJson from "./package.json";
import defaultUpdatePublicKeys from "./apps/desktop/shell/updateKeys.json";

const defaultUpdateUrl = "https://dl.codabot.app/desktop";
// 更新源与官方验签公钥默认对齐线上发布版，确保本地构建安装后可直接应用内升级；显式空字符串或自定义源不自动带入官方公钥。
const updateUrl = process.env.CODA_DESKTOP_UPDATE_URL ?? defaultUpdateUrl;
export const updatePublicKeys = process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? (updateUrl === defaultUpdateUrl ? defaultUpdatePublicKeys : "");

export default {
  app: {
    name: "Coda Bot",
    identifier: "local.coda.desktop",
    version: process.env.appVersion || packageJson.version,
    urlSchemes: ["coda"],
  },
  build: {
    mainProcess: "bun",
    // ACT: Photon 与 anydoc 按包所在目录读取 WASM/原生文件，保留原包，避免引用构建机路径。
    bun: {
      entrypoint: "apps/desktop/shell/src/index.ts", minify: true,
      external: ["@silvia-odwyer/photon-node", "@firecrawl/anydoc", "@firecrawl/anydoc-wasm"],
      define: {
        "process.env.codaMailOutlookClientId": JSON.stringify(process.env.CODA_MAIL_OUTLOOK_CLIENT_ID ?? ""),
        "process.env.codaMailGmailClientId": JSON.stringify(process.env.CODA_MAIL_GMAIL_CLIENT_ID ?? ""),
        "process.env.codaMailGmailClientSecret": JSON.stringify(process.env.CODA_MAIL_GMAIL_CLIENT_SECRET ?? ""),
        "process.env.codaAccountOrigin": JSON.stringify(process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? ""),
        "process.env.codaGatewayOrigin": JSON.stringify(process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? ""),
        "process.env.codaWorkbenchOrigin": JSON.stringify(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? ""),
        "process.env.codaUpdateUrl": JSON.stringify(updateUrl),
        "process.env.codaUpdateGithubUrl": JSON.stringify(process.env.CODA_DESKTOP_UPDATE_GITHUB_URL ?? ""),
        "process.env.codaUpdatePublicKeys": JSON.stringify(updatePublicKeys),
        "process.env.codaBridgeUpdate": JSON.stringify(process.env.CODA_DESKTOP_RUNTIME === "bridge" ? "1" : ""),
        // 桌面客户端不随包带工作台，按需从更新源下载签名包（apps/desktop/server/src/utils/workbench）；
        // 只有 shell 的 dev 模式（CODA_WEB_WORKBENCH=bundled）照旧打包，未发布的开发版本也能用 Work。
        "process.env.codaWorkbenchSource": JSON.stringify(process.env.CODA_WEB_WORKBENCH === "bundled" ? "bundled" : "installed"),
      },
    },
    copy: {
      ...(process.env.CODA_DESKTOP_RUNTIME === "bridge" ? {
        [`build/desktop/native/codaUpdate${process.platform === "win32" ? ".exe" : ""}`]: process.platform === "win32" ? "codaUpdate.exe" : "codaUpdate",
      } : {}),
      ...(process.platform === "darwin" ? {
        "build/desktop/native/audioTranscriber": "audioTranscriber",
        "build/desktop/native/systemAudioTap": "systemAudioTap",
        "build/desktop/native/libmacWindow.dylib": "libmacWindow.dylib",
      } : {}),
      "build/desktop/photon": "bun/node_modules/@silvia-odwyer/photon-node",
      "build/desktop/imageWorker.cjs": "bun/imageWorker.cjs",
      "build/desktop/node_modules/@firecrawl": "bun/node_modules/@firecrawl",
      ...(process.platform === "win32" ? {
        "build/desktop/protocol/startupLauncher.exe": "startupLauncher.exe",
        "build/desktop/protocol/shellJob.exe": "shellJob.exe",
        "build/desktop/protocol/systemAudioLoopback.exe": "systemAudioLoopback.exe",
        "build/desktop/overlay": "overlay",
        "build/desktop/protocol/protocolLauncher.exe": "protocolLauncher.exe",
        "build/desktop/protocol/saveFileDialog.exe": "saveFileDialog.exe",
        "build/desktop/protocol/updateHelper.exe": "updateHelper.exe",
        "brand/logo/windows/trayIcon.ico": "tray/trayIcon.ico",
      } : { "brand/logo/macos/trayIcon@2x.png": "tray/trayIcon.png" }),
      "build/web": "views/mainview",
      "build/mcp": "mcp",
      "packages/music/assets/lyrics": "lyrics",
      "build/tools": "tools",
      "build/modules": "modules",
      "build/agents": "agents",
      "build/nodes": "nodes",
      "build/ext": "ext",
      "packages/skills": "skills",
    },
    buildFolder: "build/desktop/app",
    artifactFolder: process.platform === "darwin"
      ? "build/desktop/artifacts/macArm64"
      : process.platform === "linux"
        ? (process.arch === "arm64" ? "build/desktop/artifacts/linuxArm64" : "build/desktop/artifacts/linuxX64")
        : "build/desktop/artifacts",
    mac: {
      entitlements: { "com.apple.security.device.audio-input": true },
      icons: "brand/logo/macos/icon.iconset",
      // ACT: CI 为 ARM 同时开启签名与公证；本地未配置凭据时仍可构建测试包。
      codesign: process.env.macCodesign === "1",
      notarize: process.env.macCodesign === "1",
    },
    win: {
      icon: "apps/desktop/shell/assets/icon.ico",
    },
    linux: {
      icon: "apps/desktop/shell/assets/iconWhiteSquare.png",
    },
  },
  release: {
    // 主更新源，同时作为发布时读取上一版生成补丁的基线。
    baseUrl: updateUrl,
    generatePatch: process.env.generateUpdatePatch === "1",
  },
  ...(process.platform === "darwin" ? {
    scripts: {
      postBuild: "apps/desktop/shell/scripts/localizeMac.ts",
      postWrap: "apps/desktop/shell/scripts/localizeMac.ts",
    },
  } : process.platform === "win32" ? {
    // 应用目录组装后、打更新包前签名，更新包与安装包里的程序都带签名；未配置证书时跳过。
    scripts: { postBuild: "apps/desktop/shell/scripts/windowsSigning.ts" },
  } : {}),
} satisfies ElectrobunConfig;

import type { ElectrobunConfig } from "electrobun";
import shared from "./generated/config.json";

if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");

export default {
  app: shared.app,
  build: {
    // ACT: 与主桌面构建一致，保留 Photon、anydoc 原包及其相邻 WASM/原生文件。
    bun: {
      entrypoint: "generated/src/index.ts", minify: true,
      external: ["@silvia-odwyer/photon-node", "@firecrawl/anydoc", "@firecrawl/anydoc-wasm"],
      define: {
        "process.env.codaAccountOrigin": JSON.stringify(process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? ""),
        "process.env.codaGatewayOrigin": JSON.stringify(process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? ""),
        "process.env.codaWorkbenchOrigin": JSON.stringify(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? ""),
        "process.env.codaUpdateUrl": JSON.stringify(process.env.CODA_DESKTOP_UPDATE_URL ?? ""),
        "process.env.codaUpdateGithubUrl": JSON.stringify(process.env.CODA_DESKTOP_UPDATE_GITHUB_URL ?? ""),
        "process.env.codaUpdatePublicKeys": JSON.stringify(process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? ""),
      },
    },
    copy: {
      "../../build/desktop/photon": "bun/node_modules/@silvia-odwyer/photon-node",
      "../../build/desktop/node_modules/@firecrawl": "bun/node_modules/@firecrawl",
      "../../build/mcp": "mcp",
      "../../packages/music/assets/lyrics": "lyrics",
      "../../build/web": "views/mainview",
      "../../build/tools": "tools",
      "../../build/modules": "modules",
      "../../build/nodes": "nodes",
      "../../build/ext": "ext",
      "../../packages/skills": "skills",
      "../../brand/logo/macos/trayIcon@2x.png": "tray/trayIcon.png",
    },
    buildFolder: "../../build/desktop/macIntel",
    artifactFolder: "../../build/desktop/artifacts/macX64",
    mac: {
      entitlements: { "com.apple.security.device.audio-input": true },
      // ACT: 原生 SDK 已预留签名空间；Intel 的 Developer ID 签名与公证仍需单独验证后开启。
      codesign: false,
      notarize: false,
    },
  },
  release: shared.release,
  scripts: {
    postBuild: "../../apps/desktop/shell/scripts/localizeMac.ts",
    postWrap: "../../apps/desktop/shell/scripts/localizeMac.ts",
  },
} satisfies ElectrobunConfig;

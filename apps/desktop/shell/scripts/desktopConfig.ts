import { appVersion } from "../../../../appVersion";
import tauri from "../tauri.conf.json";
import officialKeys from "../updateKeys.json";

const officialUrl = "https://dl.codabot.app/desktop";
const baseUrl = process.env.CODA_DESKTOP_UPDATE_URL ?? officialUrl;
export const updatePublicKeys = process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? (baseUrl === officialUrl ? officialKeys : "");

export default {
  app: { name: tauri.productName, identifier: tauri.identifier, version: appVersion },
  release: { baseUrl },
  build: {
    bun: {
      // Photon 与 anydoc 需要从包目录加载 WASM 和原生文件。
      external: ["@silvia-odwyer/photon-node", "@firecrawl/anydoc", "@firecrawl/anydoc-wasm"],
      define: {
        "process.env.codaMailOutlookClientId": JSON.stringify(process.env.CODA_MAIL_OUTLOOK_CLIENT_ID ?? ""),
        "process.env.codaMailGmailClientId": JSON.stringify(process.env.CODA_MAIL_GMAIL_CLIENT_ID ?? ""),
        "process.env.codaMailGmailClientSecret": JSON.stringify(process.env.CODA_MAIL_GMAIL_CLIENT_SECRET ?? ""),
        "process.env.codaAccountOrigin": JSON.stringify(process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? ""),
        "process.env.codaGatewayOrigin": JSON.stringify(process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? ""),
        "process.env.codaWorkbenchOrigin": JSON.stringify(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? ""),
        "process.env.codaUpdateUrl": JSON.stringify(baseUrl),
        "process.env.codaUpdateGithubUrl": JSON.stringify(process.env.CODA_DESKTOP_UPDATE_GITHUB_URL ?? ""),
        "process.env.codaUpdatePublicKeys": JSON.stringify(updatePublicKeys),
        "process.env.codaWorkbenchSource": JSON.stringify(process.env.CODA_WEB_WORKBENCH === "bundled" ? "bundled" : "installed"),
      },
    },
  },
};

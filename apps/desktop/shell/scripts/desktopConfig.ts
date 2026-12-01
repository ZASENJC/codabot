import { appVersion } from "../../../../appVersion";
import tauri from "../tauri.conf.json";
import officialKeys from "../updateKeys.json";

const officialUrl = "https://dl.codabot.app/desktop";
const baseUrl = process.env.CODA_DESKTOP_UPDATE_URL ?? officialUrl;
export const updatePublicKeys = process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? (baseUrl === officialUrl ? officialKeys : "");

export default {
  app: { name: tauri.productName, identifier: tauri.identifier, version: appVersion },
  release: { baseUrl },
};

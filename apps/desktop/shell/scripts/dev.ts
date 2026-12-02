import { $ } from "bun";
import { mkdir } from "@coda/file";
import { resolve } from "node:path";
import desktopConfig, { productEnv } from "./desktopConfig";
import { appVersion } from "../../../../appVersion";
import { startDesktopVite } from "../../web/desktopDev";

const repo = resolve(import.meta.dir, "../../../..");
const devRoot = resolve(process.env.CODA_DEV_ROOT || resolve(repo, ".tauriDev"));
const data = resolve(devRoot, "data");
const bots = resolve(devRoot, "bots");
await Promise.all([mkdir(resolve(data, "devHome"), { recursive: true }), mkdir(bots, { recursive: true })]);

const profile = desktopConfig.app;
const workbenchMode = profile.product === "bot" ? "bundled" : profile.workbenchMode;
const harnessMode = profile.product === "bot" ? "bundled" : profile.harnessMode;
const scienceMode = profile.product === "bot" ? "bundled" : profile.scienceMode;
const viteEnv: NodeJS.ProcessEnv = {
  ...process.env,
  ...productEnv(profile),
  CODA_WEB_WORKBENCH: workbenchMode,
  CODA_WEB_HARNESS: harnessMode,
  CODA_WEB_SCIENCE: scienceMode,
};
Object.assign(process.env, viteEnv);
const vite = process.env.CODA_DEV_NO_VITE === "1" ? undefined : await startDesktopVite();
const env: NodeJS.ProcessEnv = {
  ...process.env,
  ...productEnv(profile),
  TAURI_CONFIG: JSON.stringify({ productName: profile.name, identifier: profile.identifier, version: appVersion }),
  CODA_DATA_DIR: data,
  CODA_BOT_HOME: bots,
  CODA_DESKTOP_ACCOUNT_ORIGIN: process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? "https://auth.codabot.app",
  CODA_DESKTOP_GATEWAY_ORIGIN: process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? "https://gateway.codabot.app",
  CODA_DESKTOP_WORKBENCH_ORIGIN: process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? "https://web.codabot.app",
  CODA_WEB_WORKBENCH: workbenchMode,
  CODA_WEB_HARNESS: harnessMode,
  CODA_WEB_SCIENCE: scienceMode,
  appVersion,
  NODE_ENV: "dev",
  ...(vite ? { CODA_DEV_VITE_PORT: String(vite.port) } : {}),
};
const cargoArgs = profile.product === "bot" ? [] : ["--no-default-features", "--features", profile.cargoFeature];
try {
  await $`cargo run --locked -p coda-desktop --bin coda-desktop ${cargoArgs}`.cwd(repo).env(env);
} finally {
  await vite?.close();
}

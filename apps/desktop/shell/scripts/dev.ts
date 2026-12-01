import { $ } from "bun";
import { mkdir } from "@coda/file";
import { resolve } from "node:path";
import { appVersion } from "../../../../appVersion";
import { startDesktopVite } from "../../web/desktopDev";

const repo = resolve(import.meta.dir, "../../../..");
const devRoot = resolve(process.env.CODA_DEV_ROOT || resolve(repo, ".tauriDev"));
const data = resolve(devRoot, "data");
const bots = resolve(devRoot, "bots");
await Promise.all([mkdir(resolve(data, "devHome"), { recursive: true }), mkdir(bots, { recursive: true })]);

const vite = process.env.CODA_DEV_NO_VITE === "1" ? undefined : await startDesktopVite();
const env: NodeJS.ProcessEnv = {
  ...process.env,
  TAURI_CONFIG: JSON.stringify({ version: appVersion }),
  CODA_DATA_DIR: data,
  CODA_BOT_HOME: bots,
  CODA_DESKTOP_ACCOUNT_ORIGIN: process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? "https://auth.codabot.app",
  CODA_DESKTOP_GATEWAY_ORIGIN: process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? "https://gateway.codabot.app",
  CODA_DESKTOP_WORKBENCH_ORIGIN: process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? "https://web.codabot.app",
  CODA_WEB_WORKBENCH: "bundled",
  CODA_WEB_HARNESS: "bundled",
  CODA_WEB_SCIENCE: "bundled",
  appVersion,
  NODE_ENV: "dev",
  ...(vite ? { CODA_DEV_VITE_PORT: String(vite.port) } : {}),
};
try {
  await $`cargo run --locked -p coda-desktop --bin coda-desktop`.cwd(repo).env(env);
} finally {
  await vite?.close();
}

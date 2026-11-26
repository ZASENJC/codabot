import { $ } from "bun";
import { mkdir } from "@coda/file";
import { resolve } from "node:path";
import { appVersion } from "../../../../appVersion";

const repo = resolve(import.meta.dir, "../../../..");
const devRoot = resolve(process.env.CODA_DEV_ROOT || resolve(repo, ".tauriDev"));
const data = resolve(process.env.CODA_DATA_DIR || resolve(devRoot, "data"));
const bots = resolve(process.env.CODA_BOT_HOME || resolve(devRoot, "bots"));
await Promise.all([mkdir(resolve(data, "devHome"), { recursive: true }), mkdir(bots, { recursive: true })]);

const env = {
  ...process.env,
  TAURI_CONFIG: JSON.stringify({ version: appVersion }),
  CODA_DEV_BUN: process.execPath,
  CODA_DATA_DIR: data,
  CODA_BOT_HOME: bots,
  CODA_DESKTOP_ACCOUNT_ORIGIN: process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? "https://auth.codabot.app",
  CODA_DESKTOP_GATEWAY_ORIGIN: process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? "https://gateway.codabot.app",
  CODA_DESKTOP_WORKBENCH_ORIGIN: process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? "https://web.codabot.app",
  CODA_WEB_WORKBENCH: "bundled",
  codaWorkbenchSource: "bundled",
  appVersion,
  NODE_ENV: "dev",
};
const buildArgs = ["--locked", "-p", "coda-desktop", "--features", "forwarder"];
await $`cargo build ${buildArgs} --bin coda-job`.cwd(repo).env(env);
await $`cargo run ${buildArgs} --bin coda-desktop`.cwd(repo).env(env);

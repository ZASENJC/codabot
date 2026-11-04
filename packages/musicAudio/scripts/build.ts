import { mkdir, rm } from "@coda/file";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const output = join(root, "dist");
const target = join(root, "target");

async function run(command: string[]) {
  const process = Bun.spawn(command, { cwd: root, stdout: "inherit", stderr: "inherit" });
  if (await process.exited !== 0) throw new Error(`Command failed: ${command.join(" ")}`);
}

await rm(output, { recursive: true, force: true });
await mkdir(output, { recursive: true });
try {
  const version = Bun.spawn(["wasm-bindgen", "--version"], { stdout: "pipe", stderr: "inherit" });
  const text = await new Response(version.stdout).text();
  if (await version.exited !== 0 || text.trim() !== "wasm-bindgen 0.2.105") {
    throw new Error("wasm-bindgen-cli 0.2.105 is required");
  }
  await run(["cargo", "build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "--target-dir", target]);
  await run(["wasm-bindgen", "--target", "web", "--out-dir", output, join(target, "wasm32-unknown-unknown/release/coda_audio_tools.wasm")]);
} catch (error) {
  await rm(output, { recursive: true, force: true });
  throw error;
}

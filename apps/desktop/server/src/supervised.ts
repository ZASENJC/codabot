import { createInterface } from "node:readline";
import { attachHostControl } from "@coda/host/control";

// Not an HTTP route. Only the headless Rust parent writes this inherited stdin.
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity })[Symbol.asyncIterator]();
const first = await lines.next();
if (first.done) throw new Error("缺少受監管的啟動管道");
const boot = JSON.parse(first.value);
if (boot.type !== "boot" || boot.pluginHost !== 1 || !/^[\w-]{43}$/.test(boot.key)) throw new Error("無效的啟動握手");
// Always begin a fresh line, even after a progress message without a trailing newline.
const control = attachHostControl(frame => process.stdout.write(`\n${boot.key} ${JSON.stringify(frame)}\n`));
void (async () => {
  try { for await (const line of lines) control.receive(JSON.parse(line)); }
  finally { control.close(); process.exit(); }
})();
await import("./index");

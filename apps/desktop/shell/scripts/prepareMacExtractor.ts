import { $ } from "bun";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeAtomicSync, writeFileSync } from "@coda/file";
import { createHash } from "node:crypto";
import { resolve } from "node:path";

if (process.platform !== "darwin" || process.arch !== "arm64") throw new Error("修复版安装器需要在 Apple Silicon Mac 上准备。");

const cache = resolve(import.meta.dir, "../../../../.cottontail-tmp/macExtractor");
const source = resolve(cache, "source");
const zigDirectory = resolve(cache, "zig");
const sourceUrl = "https://codeload.github.com/blackboardsh/electrobun/tar.gz/8d09d15db791f346e419efd452d6759750addb62";
const zigUrl = process.env.CODA_ZIG_ARCHIVE_URL || "https://ziglang.org/download/0.16.0/zig-aarch64-macos-0.16.0.tar.xz";

async function unpack(name: string, url: string, checksum: string, target: string) {
  const archive = resolve(cache, name);
  const temporary = `${archive}.download`;
  if (!existsSync(archive)) {
    try {
      await $`curl -fL --retry 3 -o ${temporary} ${url}`;
      const contents = readFileSync(temporary);
      if (createHash("sha256").update(contents).digest("hex") !== checksum) throw new Error(`下载校验失败：${name}`);
      renameSync(temporary, archive);
    } finally {
      rmSync(temporary, { force: true });
    }
  }
  if (createHash("sha256").update(readFileSync(archive)).digest("hex") !== checksum) throw new Error(`缓存校验失败：${archive}`);
  const marker = resolve(target, ".sourceVersion");
  if (!existsSync(marker) || readFileSync(marker, "utf8") !== checksum) {
    rmSync(target, { recursive: true, force: true });
    mkdirSync(target, { recursive: true });
    try {
      await $`tar -xf ${archive} --strip-components=1 -C ${target}`;
      writeFileSync(marker, checksum);
    } catch (error) { rmSync(target, { recursive: true, force: true }); throw error; }
  }
}

mkdirSync(cache, { recursive: true });
// 补丁只打在干净源码上，补丁内容变化后旧缓存不会留下旧补丁。
rmSync(source, { recursive: true, force: true });
await unpack("electrobun.tar.gz", sourceUrl, "d353618091381bbbdd2762a07a5498080bd856b2cced0095013fde5ae44b051e", source);
await unpack("zig.tar.xz", zigUrl, "b23d70deaa879b5c2d486ed3316f7eaa53e84acf6fc9cc747de152450d401489", zigDirectory);

const extractor = resolve(source, "package/src/extractor");
const mainPath = resolve(extractor, "main.zig");
const anchor = "    // Keep at most one previous outer app bundle until the matching retained";
const stage = `    const target_stage = try std.fmt.allocPrint(allocator, "{s}.stage-{s}", .{ APPBUNDLE_PATH, createMacosInstallNonce() });
    defer allocator.free(target_stage);
    try std.Io.Dir.createDirAbsolute(g_io, target_stage, .default_dir);
    defer std.Io.Dir.cwd().deleteTree(g_io, target_stage) catch {};
    const staged_bundle = try std.fs.path.join(allocator, &.{ target_stage, bundleFileName });
    defer allocator.free(staged_bundle);
    try extractTarFileQuiet(tarPath, target_stage);

`;
const original = "    try std.Io.Dir.renameAbsolute(newBundlePath, APPBUNDLE_PATH, g_io);";
// 安装器提交后会停在“安装完成”窗口等用户点关闭，进程被结束时 defer 不执行，所以换位后立刻删除中转目录；defer 只兜底换位前的失败。
const replacement = `    try std.Io.Dir.renameAbsolute(staged_bundle, APPBUNDLE_PATH, g_io);
    std.Io.Dir.cwd().deleteTree(g_io, target_stage) catch |err| {
        std.debug.print("WARNING: Failed to remove macOS install stage: {}\\n", .{err});
    };`;
const main = readFileSync(mainPath, "utf8");
if (main.split(original).length !== 2 || main.split(anchor).length !== 2) throw new Error("安装器源码与预期不符。");
writeFileSync(mainPath, main.replace(anchor, stage + anchor).replace(original, replacement));
const output = resolve(cache, "extractor");
rmSync(output, { force: true });
await $`${resolve(zigDirectory, "zig")} build -Doptimize=ReleaseFast`.cwd(extractor);
writeAtomicSync(output, readFileSync(resolve(extractor, "zig-out/bin/extractor")), { mode: 0o755 });
console.log(`已准备 macOS 安装器：${resolve(cache, "extractor")}`);

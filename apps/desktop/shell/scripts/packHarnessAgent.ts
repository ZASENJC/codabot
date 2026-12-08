// 构建并签名可选远端助手（crates/codaHarness/agent）：为 x86_64 与 aarch64 各编出体积优先的 musl 静态二进制，
// 复制为 <输出目录>/harnessAgent-<版本>-<架构>，签名声明写入 harnessAgent-<版本>.sig.json（kind: "harnessAgent"，
// payload 见 @coda/contracts/desktop 的 harnessAgentReleasePayload，覆盖版本、协议号与各架构的大小和 SHA-256）。
// 由 publishRelease.ts 调用，私钥只在发布时注入；隔离测试可用测试密钥单独运行。
// 构建机要求：Rust 经 rustup 安装；构建前自动补装 `x86_64-unknown-linux-musl` 与 `aarch64-unknown-linux-musl` 目标（已装时不重复下载），
// 两个目标都用 Rust 自带的 `rust-lld` 与自包含的 musl 运行库链接，不需要交叉 gcc 或系统包。
// 用法：CODA_UPDATE_SIGNING_KEY=<PEM> bun apps/desktop/shell/scripts/packHarnessAgent.ts <输出目录>
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import { join, resolve } from "node:path";
import { harnessAgentArches, harnessAgentProtocol, harnessAgentSizeLimit, parseHarnessAgentReleasePayload, type harnessAgentArch, type harnessAgentReleasePayload } from "@coda/contracts/desktop";
import desktopConfig from "./desktopConfig";
import { buildEnvironment, projectDir } from "./releaseShared";
import { loadSigningKey, signPayload } from "./updateSigning";

const targets: Record<harnessAgentArch, { triple: string; linkerVariable: string }> = {
  linuxX64: { triple: "x86_64-unknown-linux-musl", linkerVariable: "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER" },
  linuxArm64: { triple: "aarch64-unknown-linux-musl", linkerVariable: "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER" },
};
const binaryName = "codaHarnessAgent";

if (process.argv.length !== 3) throw new Error("用法：bun apps/desktop/shell/scripts/packHarnessAgent.ts <输出目录>");
const outputDirectory = resolve(process.argv[2]!);
const privateKey = loadSigningKey();
const version = desktopConfig.app.version;
// 默认隔离到独立 Cargo 目标目录，避免与 selfBuild.ts 并行跑的桌面构建争抢同一把 target/.cargo-lock。
const targetDir = process.env.CARGO_TARGET_DIR?.trim() || join(projectDir, "target/harnessAgent");
mkdirSync(outputDirectory, { recursive: true });
// 发布机（macOS）缺少 musl 目标时整次发布会在已构建完各平台后中止，所以构建前先补装；rustup 对已装目标是空操作。
execFileSync("rustup", ["target", "add", ...harnessAgentArches.map(arch => targets[arch].triple)], { cwd: projectDir, stdio: "inherit", env: buildEnvironment() });

const files: harnessAgentReleasePayload["files"] = {};
for (const arch of harnessAgentArches) {
  const { triple, linkerVariable } = targets[arch];
  execFileSync("cargo", ["build", "--locked", "--profile", "agent", "-p", "coda-harness-agent", "--target", triple], {
    cwd: projectDir, stdio: "inherit", env: { ...buildEnvironment(), CARGO_TARGET_DIR: targetDir, [linkerVariable]: "rust-lld" },
  });
  const content = readFileSync(join(targetDir, triple, "agent", binaryName));
  if (!content.byteLength || content.byteLength > harnessAgentSizeLimit) throw new Error(`${arch} 助手大小超出限制：${content.byteLength} 字节`);
  files[arch] = { sha256: createHash("sha256").update(content).digest("hex"), size: content.byteLength };
  writeAtomicSync(join(outputDirectory, `harnessAgent-${version}-${arch}`), content, { mode: 0o644 });
}
const payload: harnessAgentReleasePayload = { kind: "harnessAgent", version, protocol: harnessAgentProtocol, files };
parseHarnessAgentReleasePayload(JSON.stringify(payload));
writeAtomicSync(join(outputDirectory, `harnessAgent-${version}.sig.json`), JSON.stringify(signPayload(payload, privateKey)), { mode: 0o644 });
console.log(`已签名远端助手 ${version}（协议 ${harnessAgentProtocol}）：${Object.entries(files).map(([arch, file]) => `${arch} ${file!.size} 字节`).join("，")}`);

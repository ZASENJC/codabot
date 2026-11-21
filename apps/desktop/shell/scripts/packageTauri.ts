import { $ } from "bun";
import { cp, mkdir, mkdtemp, readdir, rename, rm } from "@coda/file";
import { join, resolve } from "node:path";
import { assertWindowsSigned, signWindowsFiles, windowsSigningConfigured } from "./windowsSigning";
import { versionPattern } from "./releaseShared";

const shell = resolve(import.meta.dir, "..");
const repo = resolve(shell, "../../..");
const version = process.env.appVersion;
const hash = process.env.CODA_DESKTOP_BUILD_HASH;
if (!process.env.CODA_DESKTOP_UPDATE_HELPER) throw new Error("package:tauri 須提供 I 編譯完成的 CODA_DESKTOP_UPDATE_HELPER");
if (!version || !versionPattern.test(version) || !hash || !/^[a-zA-Z0-9]{1,64}$/.test(hash)) {
  throw new Error("package:tauri 須提供合法的 appVersion 和本次唯一的 CODA_DESKTOP_BUILD_HASH");
}
const mac = process.platform === "darwin" && process.arch === "arm64";
const win = process.platform === "win32" && process.arch === "x64";
const linux = process.platform === "linux" && process.arch === "x64";
if (!mac && !win && !linux) throw new Error("Tauri 正式打包只支援 macOS ARM64、Windows x64、Linux x64");
const stage = join(repo, "build/tauri");
const target = join(repo, "target");
const output = join(repo, "build/desktop/tauri", mac ? "macArm64" : win ? "windowsX64" : "linuxX64");
const env: NodeJS.ProcessEnv = { ...process.env, CARGO_TARGET_DIR: target, CODA_WEB_WORKBENCH: "installed" };
let identity = "-";
if (mac && env.macCodesign === "1") {
  identity = env.ELECTROBUN_DEVELOPER_ID || env.APPLE_SIGNING_IDENTITY || "";
  env.APPLE_API_KEY ??= env.ELECTROBUN_APPLEAPIKEY;
  env.APPLE_API_ISSUER ??= env.ELECTROBUN_APPLEAPIISSUER;
  env.APPLE_API_KEY_PATH ??= env.ELECTROBUN_APPLEAPIKEYPATH;
  if (!identity || identity === "-" || !env.APPLE_API_KEY || !env.APPLE_API_ISSUER || !env.APPLE_API_KEY_PATH) {
    throw new Error("正式 macOS 簽名及公證設定不完整");
  }
}
await $`${process.execPath} run stage:tauri`.cwd(shell).env(env);
await mkdir(resolve(output, ".."), { recursive: true });
const work = await mkdtemp(`${output}.`);
try {
  if (mac) {
    // 嵌在 Resources 的 Mach-O 不是 Tauri 的 sidecar 清單；須在 .app、DMG 簽章／公證前簽好。
    const timestamp = identity === "-" ? [] : ["--timestamp"];
    const native = ["app/codaUpdate", "app/shellJob", "app/audioTranscriber", "app/systemAudioTap",
      ...(await readdir(join(stage, "app"), { recursive: true })).filter(path => /\.(node|dylib)$/.test(path)).map(path => `app/${path}`),
    ];
    for (const name of native) {
      await $`codesign --force --options runtime ${timestamp} --sign ${identity} ${join(stage, name)}`;
    }
    await $`codesign --force --options runtime ${timestamp} --preserve-metadata=entitlements --sign ${identity} ${join(stage, "bin/bun")}`;
    const settings = { version, bundle: { macOS: { signingIdentity: identity }, resources: {
      "../../../build/tauri/app/": "app/", "../../../build/tauri/bin/": "bin/", "../../../build/tauri/version.json": "version.json",
    } } };
    await $`${process.execPath} run tauri build --ci --bundles app,dmg --config ${JSON.stringify(settings)} -- --locked`.cwd(shell).env(env);
    const bundle = join(target, "release/bundle");
    await cp(join(bundle, "macos/Coda Bot.app"), join(work, "Coda Bot.app"), { recursive: true, verbatimSymlinks: true });
    for (const name of [...native, "bin/bun"]) {
      await $`codesign --verify --strict ${join(work, "Coda Bot.app/Contents/Resources", name)}`;
    }
    await $`codesign --verify --deep --strict ${join(work, "Coda Bot.app")}`;
    const names = (await readdir(join(bundle, "dmg"))).filter(name => name.endsWith(`_${version}_aarch64.dmg`));
    if (names.length !== 1) throw new Error("未找到本次 Coda Bot DMG");
    await cp(join(bundle, "dmg", names[0]!), join(work, "macos-arm64-CodaBot.dmg"));
  } else {
    env.TAURI_CONFIG = JSON.stringify({ version });
    await $`cargo build --release --locked -p coda-desktop --bin coda-desktop`.cwd(repo).env(env);
    const app = join(work, "CodaBot");
    const resources = join(app, "Resources");
    await cp(join(stage, "bin"), join(app, "bin"), { recursive: true });
    await cp(join(stage, "app"), join(resources, "app"), { recursive: true });
    await cp(join(stage, "version.json"), join(resources, "version.json"));
    await cp(join(target, "release", win ? "coda-desktop.exe" : "coda-desktop"), join(app, "bin", win ? "launcher.exe" : "launcher"));
    if (win) {
      await $`cargo build --release --locked -p coda-desktop --features forwarder --bin coda-forward`.cwd(repo).env(env);
      for (const name of ["startupLauncher", "protocolLauncher"]) {
        await cp(join(target, "release/coda-forward.exe"), join(resources, `app/${name}.exe`));
      }
      await cp(join(shell, "assets/icon.ico"), join(resources, "app.ico"));
      // Tauri 複製未修改 PE 的 Bun，不能沿用舊 Electrobun 對遞迴 bun.exe 的例外。
      signWindowsFiles([app, join(app, "bin/bun.exe")]);
      if (windowsSigningConfigured()) {
        for (const name of ["bin/launcher.exe", "bin/bun.exe", "Resources/app/codaUpdate.exe"]) assertWindowsSigned(join(app, name));
      }
    }
  }
  await rm(output, { recursive: true, force: true });
  await rename(work, output);
} finally {
  await rm(work, { recursive: true, force: true });
}

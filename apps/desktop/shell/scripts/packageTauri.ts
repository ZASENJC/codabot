import { $ } from "bun";
import { cp, mkdir, mkdtemp, readdir, rename, rm } from "@coda/file";
import { join, resolve } from "node:path";
import { assertWindowsSigned, signWindowsFiles, windowsSigningConfigured } from "./windowsSigning";
import desktopConfig, { productEnv, type ModulePackMode } from "./desktopConfig";
import { buildEnvironment, versionPattern } from "./releaseShared";

const shell = resolve(import.meta.dir, "..");
const repo = resolve(shell, "../../..");
const profile = desktopConfig.app;
const version = profile.version;
const hash = process.env.CODA_DESKTOP_BUILD_HASH ?? crypto.randomUUID().replaceAll("-", "");
if (!version || !versionPattern.test(version) || !hash || !/^[a-zA-Z0-9]{1,64}$/.test(hash)) {
  throw new Error("package:tauri 須提供合法的 appVersion 和本次唯一的 CODA_DESKTOP_BUILD_HASH");
}
const mac = process.platform === "darwin" && process.arch === "arm64";
const win = process.platform === "win32" && process.arch === "x64";
const linux = process.platform === "linux" && process.arch === "x64";
if (!mac && !win && !linux) throw new Error("Tauri 正式打包只支援 macOS ARM64、Windows x64、Linux x64");
const stage = join(repo, "build/tauri");
const target = resolve(repo, process.env.CARGO_TARGET_DIR || "target");
const output = join(repo, "build/desktop/tauri", mac ? "macArm64" : win ? "windowsX64" : "linuxX64");
const cargoFeatureArgs = profile.product === "bot" ? [] : ["--no-default-features", "--features", profile.cargoFeature];
// 本机从源码构建自用时设 CODA_LOCAL_MODULES=1：Work、Harness、Science 前端随应用打包。缺省加载更新源上同版本号的签名包，
// 版本号没变时界面会停在已发布的旧代码，与新的宿主不配套。发布构建不允许使用。
const localModules = process.env.CODA_LOCAL_MODULES === "1";
if (localModules && process.env.macCodesign === "1") throw new Error("CODA_LOCAL_MODULES 只用于本机自用构建，不能用于正式发布");
const moduleMode = (mode: ModulePackMode): ModulePackMode => (localModules && mode === "installed" ? "bundled" : mode);
const env: NodeJS.ProcessEnv = {
  ...buildEnvironment(),
  ...productEnv(profile),
  appVersion: version,
  CODA_DESKTOP_BUILD_HASH: hash,
  CARGO_TARGET_DIR: target,
  CODA_WEB_WORKBENCH: moduleMode(profile.workbenchMode),
  CODA_WEB_HARNESS: moduleMode(profile.harnessMode),
  CODA_WEB_SCIENCE: moduleMode(profile.scienceMode),
};
async function detectLocalMacIdentity(): Promise<{ hash: string; name: string } | undefined> {
  const output = await $`security find-identity -v -p codesigning`.nothrow().text();
  const identities = output
    .split(/\r?\n/)
    .map(line => /^\s*\d+\)\s+([0-9A-Fa-f]{40})\s+"([^"]+)"/.exec(line))
    .filter((match): match is RegExpExecArray => Boolean(match))
    .map(match => ({ hash: match[1]!, name: match[2]! }));
  return (
    identities.find(item => item.name.startsWith("Developer ID Application:")) ??
    identities.find(item => item.name.startsWith("Apple Development:"))
  );
}

let identity = "-";
if (mac) {
  if (env.macCodesign === "1") {
    identity = (env.APPLE_SIGNING_IDENTITY || "").trim();
    // 正式發佈走 API Key 公證，移除殘留 Apple ID 變數避免 tauri-bundler 優先誤走 Apple ID 路徑。
    for (const key of ["APPLE_ID", "APPLE_PASSWORD", "APPLE_TEAM_ID"]) {
      delete env[key];
    }
    if (!identity || identity === "-" || !env.APPLE_API_KEY || !env.APPLE_API_ISSUER || !env.APPLE_API_KEY_PATH) {
      throw new Error("正式 macOS 簽名及公證設定不完整");
    }
  } else {
    // 非正式發佈一律清掉公證與臨時憑證環境變數（含 macCodesign=0 與顯式 ad-hoc），避免 tauri-bundler 誤啟公證或讀入外部 P12。
    for (const key of [
      "APPLE_API_KEY",
      "APPLE_API_ISSUER",
      "APPLE_API_KEY_PATH",
      "APPLE_ID",
      "APPLE_PASSWORD",
      "APPLE_TEAM_ID",
      "APPLE_CERTIFICATE",
      "APPLE_CERTIFICATE_PASSWORD",
      "APPLE_PROVIDER_SHORT_NAME",
    ]) {
      delete env[key];
    }
    const explicit = (env.APPLE_SIGNING_IDENTITY || "").trim();
    if (env.macCodesign !== "0" && explicit !== "-") {
      // 本机构建默认用固定证书签名（Developer ID 优先，其次 Apple Development），保持稳定的 Team ID 与 designated requirement，
      // 避免 ad-hoc 每次重编译改变 CDHash 导致 macOS 登录钥匙串授权反复失效；明确设 macCodesign=0 或 APPLE_SIGNING_IDENTITY=- 仍退回 ad-hoc。
      if (explicit) {
        identity = explicit;
        console.log(`本機 macOS 固定簽名：${identity}`);
      } else {
        const detected = await detectLocalMacIdentity();
        if (detected) {
          identity = detected.hash;
          console.log(`本機 macOS 固定簽名：${detected.name} (${detected.hash})`);
        } else {
          console.warn("未偵測到本機 macOS 程式碼簽名證書，退回 ad-hoc 簽名（重裝後可能重新觸發鑰匙串授權）。");
        }
      }
    }
  }
  env.APPLE_SIGNING_IDENTITY = identity;
}
if (!env.CODA_DESKTOP_UPDATE_HELPER) {
  await $`cargo build --locked --release -p coda-core --bin codaUpdate`.cwd(repo).env(env);
  env.CODA_DESKTOP_UPDATE_HELPER = join(target, "release", win ? "codaUpdate.exe" : "codaUpdate");
}
// Windows / Linux 直接用 cargo 编译外壳，编译不读 build/ 下的前端产物（tauri.conf.json 没有 frontendDist，资源在运行时从 Resources/app 读），
// 所以与前端 stage 同时进行：发布构建大半时间是 coda-runtime 等大 crate 的单线程前端，前端构建正好用上空闲的核。
// Windows 的 coda-forward 只由空的 forwarder 特性开关，与主程序同一次调用编译，免得特性集变化把 coda-desktop 整个 lib 再编一遍。
const compileShell = mac ? Promise.resolve() : (async () => {
  const features = win
    ? profile.product === "bot" ? ["--features", "forwarder"] : ["--no-default-features", "--features", `${profile.cargoFeature},forwarder`]
    : cargoFeatureArgs;
  const bins = win ? ["--bin", "coda-desktop", "--bin", "coda-forward"] : ["--bin", "coda-desktop"];
  await $`cargo build --release --locked -p coda-desktop ${bins} ${features}`.cwd(repo)
    .env({ ...env, TAURI_CONFIG: JSON.stringify({ productName: profile.name, identifier: profile.identifier, version }) });
})();
// 任一边失败都等另一边结束再抛出，不留下仍在写 target 或 build 的子进程。
const [staged, compiled] = await Promise.allSettled([$`${process.execPath} run stage:tauri`.cwd(shell).env(env), compileShell]);
for (const result of [staged, compiled]) if (result.status === "rejected") throw result.reason;
await mkdir(resolve(output, ".."), { recursive: true });
const work = await mkdtemp(`${output}.`);
try {
  if (mac) {
    // 嵌在 Resources 的 Mach-O 不是 Tauri 的 sidecar 清單；須在 .app、DMG 簽章／公證前簽好。
    // 僅正式發佈（macCodesign=1）向 Apple TSA 申請時間戳，本機固定簽名停用遠端時間戳避免離線失敗。
    const timestamp = env.macCodesign === "1" ? ["--timestamp"] : identity === "-" ? [] : ["--timestamp=none"];
    const native = ["app/codaUpdate", "app/audioTranscriber", "app/systemAudioTap", "app/systemOcr",
      ...(await readdir(join(stage, "app"), { recursive: true })).filter(path => /\.(node|dylib)$/.test(path)).map(path => `app/${path}`),
    ];
    for (const name of native) {
      await $`codesign --force --options runtime ${timestamp} --sign ${identity} ${join(stage, name)}`;
    }
    const settings = {
      productName: profile.name,
      identifier: profile.identifier,
      version,
      bundle: {
        macOS: { signingIdentity: identity },
        resources: {
          "../../../build/tauri/app/": "app/",
          "../../../build/tauri/version.json": "version.json",
        },
      },
    };
    await $`${process.execPath} run tauri build --ci --bundles app,dmg --config ${JSON.stringify(settings)} -- --locked ${cargoFeatureArgs}`.cwd(shell).env(env);
    const bundle = join(target, "release/bundle");
    const appDirName = profile.topDirMac;
    await cp(join(bundle, "macos", appDirName), join(work, appDirName), { recursive: true, verbatimSymlinks: true });
    for (const name of native) {
      await $`codesign --verify --strict ${join(work, appDirName, "Contents/Resources", name)}`;
    }
    await $`codesign --verify --deep --strict ${join(work, appDirName)}`;
    const names = (await readdir(join(bundle, "dmg"))).filter(name => name.endsWith(`_${version}_aarch64.dmg`));
    if (names.length !== 1) throw new Error(`未找到本次 ${profile.name} DMG`);
    const dmg = join(work, profile.dmgName);
    await cp(join(bundle, "dmg", names[0]!), dmg);
    if (env.macCodesign === "1") {
      // Tauri 给 .app 提交公证，作为下载入口的最终 DMG 需单独取得票据。
      const ticket = await $`xcrun notarytool submit ${dmg} --key ${env.APPLE_API_KEY_PATH!} --key-id ${env.APPLE_API_KEY!} --issuer ${env.APPLE_API_ISSUER!} --wait --output-format json`.quiet().json();
      if (ticket.status !== "Accepted") throw new Error(`DMG 公证未通过：${ticket.status}（${ticket.id}）`);
      await $`xcrun stapler staple ${dmg}`;
      await $`xcrun stapler validate ${dmg}`;
    }
  } else {
    const app = join(work, profile.topDirOther);
    const resources = join(app, "Resources");
    await mkdir(join(app, "bin"), { recursive: true });
    await cp(join(stage, "app"), join(resources, "app"), { recursive: true });
    await cp(join(stage, "version.json"), join(resources, "version.json"));
    await cp(join(target, "release", win ? "coda-desktop.exe" : "coda-desktop"), join(app, "bin", win ? "launcher.exe" : "launcher"));
    if (win) {
      for (const name of ["startupLauncher", "protocolLauncher"]) {
        await cp(join(target, "release/coda-forward.exe"), join(resources, `app/${name}.exe`));
      }
      await cp(join(shell, "assets/icon.ico"), join(resources, "app.ico"));
      signWindowsFiles([app]);
      if (windowsSigningConfigured()) {
        for (const name of ["bin/launcher.exe", "Resources/app/codaUpdate.exe"]) assertWindowsSigned(join(app, name));
      }
    }
  }
  await rm(output, { recursive: true, force: true });
  await rename(work, output);
} finally {
  await rm(work, { recursive: true, force: true });
}

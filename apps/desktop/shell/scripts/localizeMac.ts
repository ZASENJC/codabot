import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeAtomicSync, writeFileSync } from "@coda/file";
import { basename, join } from "node:path";

if (process.env.ELECTROBUN_OS === "macos") {
  const buildDir = process.env.ELECTROBUN_BUILD_DIR;
  if (!buildDir) throw new Error("缺少 ELECTROBUN_BUILD_DIR，无法设置 macOS 应用语言。");

  const bundlePath = process.env.ELECTROBUN_WRAPPER_BUNDLE_PATH ?? readdirSync(buildDir, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && entry.name.endsWith(".app"))
    .map((entry) => join(buildDir, entry.name))
    .find((path) => existsSync(join(path, "Contents", "Info.plist")));
  if (!bundlePath) throw new Error(`未找到待本地化的 macOS 应用：${buildDir}`);
  if (basename(bundlePath) !== "Coda Bot.app") {
    throw new Error(`macOS 应用包名称必须固定为 Coda Bot.app，实际为：${basename(bundlePath)}`);
  }
  if (process.env.ELECTROBUN_WRAPPER_BUNDLE_PATH && process.env.ELECTROBUN_ARCH === "arm64") {
    const extractor = join(import.meta.dir, "../../../../.cottontail-tmp/macExtractor/extractor");
    if (!existsSync(extractor)) throw new Error("请先运行 bun apps/desktop/shell/scripts/prepareMacExtractor.ts 准备 macOS 安装器。");
    writeAtomicSync(join(bundlePath, "Contents/MacOS/launcher"), readFileSync(extractor), { mode: 0o755 });
  }

  const plistPath = join(bundlePath, "Contents", "Info.plist");
  let plist = readFileSync(plistPath, "utf8");
  // ACT: SDK 当前生成 XML；如果改为二进制 plist，应改用 macOS 的 plutil。
  if (!/<\/dict>\s*<\/plist>\s*$/.test(plist)) throw new Error(`不支持的 Info.plist 格式：${plistPath}`);
  const bundleName = plist.match(/<key>CFBundleName<\/key>\s*<string>([^<]+)<\/string>/)?.[1];
  if (!bundleName) throw new Error(`无法读取应用名称：${plistPath}`);

  for (const [key, value] of [
    ["CFBundleName", "<string>Coda Bot</string>"],
    ["CFBundleDisplayName", "<string>Coda Bot</string>"],
    ["LSHasLocalizedDisplayName", "<true/>"],
    ["CFBundleDevelopmentRegion", "<string>zh-Hans</string>"],
    ["CFBundleLocalizations", "<array><string>zh-Hans</string><string>en</string></array>"],
    ["NSMicrophoneUsageDescription", "<string>用于语音输入和显示麦克风音量。</string>"],
    ["NSSpeechRecognitionUsageDescription", "<string>用于将语音转换为输入文字。</string>"],
    ["NSAudioCaptureUsageDescription", "<string>用于让对话定位条随正在播放的音乐律动，只计算节奏，不录音、不上传。</string>"],
  ] as const) {
    const existing = new RegExp(`<key>${key}</key>\\s*(?:<(string|array)>[\\s\\S]*?</\\1>|<(?:true|false)\\s*/>)`);
    if (existing.test(plist)) {
      plist = plist.replace(existing, `<key>${key}</key>${value}`);
    } else {
      plist = plist.replace(/<\/dict>\s*<\/plist>\s*$/, `  <key>${key}</key>\n  ${value}\n</dict>\n</plist>`);
    }
  }
  writeFileSync(plistPath, plist);

  for (const locale of ["zh-Hans", "en"]) {
    const resourceDir = join(bundlePath, "Contents", "Resources", `${locale}.lproj`);
    mkdirSync(resourceDir, { recursive: true });
    writeFileSync(join(resourceDir, "InfoPlist.strings"),
      `CFBundleName = "Coda Bot";\nCFBundleDisplayName = "Coda Bot";\n`);
  }
  console.log(`已设置 macOS 简体中文本地化：${bundlePath}`);

  // 没有 Developer ID 证书时，主程序只有链接器生成的临时签名，签名标识是文件名 launcher，系统隐私授权弹窗因此显示“launcher”。
  // 在包外单独给主程序重签临时签名、标识改为 CFBundleIdentifier，再写回包内。不封存整包资源：Electrobun 在 postBuild 之后
  // 还会写入 version.json，整包封存会被破坏，下载后可能被系统判定为已损坏；单签主程序与原来的链接器签名同样不封存资源。
  // ACT: 临时签名按代码摘要识别，每个新版本都会重新请求一次授权；配置 Developer ID 证书（macCodesign=1）后由 Electrobun 正式签名，这里跳过。
  const bundleIdentifier = plist.match(/<key>CFBundleIdentifier<\/key>\s*<string>([^<]+)<\/string>/)?.[1];
  if (!process.env.ELECTROBUN_WRAPPER_BUNDLE_PATH && process.env.macCodesign !== "1" && bundleIdentifier) {
    const launcher = join(bundlePath, "Contents/MacOS/launcher");
    const staging = join(buildDir, ".launcherSigning");
    writeAtomicSync(staging, readFileSync(launcher), { mode: 0o755 });
    const signed = Bun.spawnSync(["codesign", "--force", "--sign", "-", "--identifier", bundleIdentifier, staging], { stdout: "inherit", stderr: "inherit" });
    if (signed.exitCode !== 0) {
      rmSync(staging, { force: true });
      throw new Error(`macOS 主程序临时签名失败：${launcher}`);
    }
    writeAtomicSync(launcher, readFileSync(staging), { mode: 0o755 });
    rmSync(staging, { force: true });
    console.log(`已将 macOS 主程序签名标识设为 ${bundleIdentifier}`);
  }
}

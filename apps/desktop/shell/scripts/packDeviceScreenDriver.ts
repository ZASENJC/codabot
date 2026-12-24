// 制作设备屏幕的 Windows 驱动包：编译、写入版本、生成目录文件并签名，结果放在驱动目录的 package/，随仓库提交。
// 驱动很少改动，只在改动后于 Windows x64 上手动运行一次；应用构建直接嵌入已签好的包。
//   bun apps/desktop/shell/scripts/packDeviceScreenDriver.ts
// 证书独立于应用签名，只用于代码签名，私钥不可导出，保存在当前用户的证书库；没有时自动新建。
import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "@coda/file";
import { createHash } from "node:crypto";
import { join, resolve } from "node:path";

if (process.platform !== "win32" || process.arch !== "x64") throw new Error("制作驱动包需要 Windows x64 环境。");

const wdkVersion = "10.0.26100.6584";
const wdkHash = "c393d03dfb640b5c92f546b32f6770ef68cd3aaf691956e7d66d8e2c28a1b55e";
const certificateSubject = "CN=Coda Device Screen Driver";
const timestampServer = "http://timestamp.digicert.com";

const projectDir = resolve(import.meta.dirname, "../../../..");
const driverDir = join(projectDir, "crates/codaDeviceScreen/driver");
const packageDir = join(driverDir, "package");
const buildDir = join(projectDir, "build/deviceScreenDriver");
const wdkDir = join(buildDir, `wdk${wdkVersion}`);
const wdkRoot = join(wdkDir, "c");

if (!existsSync(join(wdkRoot, "bin"))) {
  mkdirSync(wdkDir, { recursive: true });
  const archive = join(wdkDir, "wdk.nupkg");
  const name = "microsoft.windows.wdk.x64";
  await $`curl.exe --fail --location --max-time 900 --output ${archive} https://api.nuget.org/v3-flatcontainer/${name}/${wdkVersion}/${name}.${wdkVersion}.nupkg`;
  const hash = createHash("sha256").update(readFileSync(archive)).digest("hex");
  if (hash !== wdkHash) throw new Error("WDK 包校验失败。");
  await $`tar.exe -xf ${archive} -C ${wdkDir} c`;
  rmSync(archive, { force: true });
}

await $`cargo build --release --locked --target x86_64-pc-windows-msvc`.cwd(driverDir).env({
  ...process.env,
  codaWdkRoot: wdkRoot,
  CARGO_TARGET_DIR: join(buildDir, "target"),
  // 驱动宿主进程里不保证有 C 运行库。
  RUSTFLAGS: "-Ctarget-feature=+crt-static",
});

const manifest = Bun.TOML.parse(readFileSync(join(driverDir, "Cargo.toml"), "utf8")) as { package: { version: string } };
const [year, month, day] = new Date().toISOString().slice(0, 10).split("-");
const template = readFileSync(join(driverDir, "codaDeviceScreen.inf"), "utf8");
rmSync(packageDir, { recursive: true, force: true });
mkdirSync(packageDir, { recursive: true });
const dll = join(packageDir, "codaDeviceScreen.dll");
const catalog = join(packageDir, "codaDeviceScreen.cat");
const certificate = join(packageDir, "codaDeviceScreen.cer");
copyFileSync(join(buildDir, "target/x86_64-pc-windows-msvc/release/codaDeviceScreen.dll"), dll);
writeFileSync(
  join(packageDir, "codaDeviceScreen.inf"),
  template.replace(/^DriverVer =.*$/m, `DriverVer = ${month}/${day}/${year},${manifest.package.version}.0`).replace(/\r?\n/g, "\r\n"),
);

// 先签动态库再生成目录文件，目录里记录的是签名后的哈希。
await sign(dll);
await $`${join(wdkRoot, "bin/10.0.26100.0/x86/Inf2Cat.exe")} /driver:${packageDir} /os:10_X64 /uselocaltime`;
await sign(catalog);
console.log(`驱动包已生成：${packageDir}`);

async function sign(path: string) {
  const quote = (value: string) => `'${value.replaceAll("'", "''")}'`;
  await $`powershell.exe -NoProfile -NonInteractive -Command ${`
$ErrorActionPreference = 'Stop'
$store = 'Cert:\\CurrentUser\\My'
$cert = Get-ChildItem $store -CodeSigningCert | Where-Object { $_.Subject -eq '${certificateSubject}' -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date) } | Select-Object -First 1
if (-not $cert) {
  $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject '${certificateSubject}' -CertStoreLocation $store -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -KeyExportPolicy NonExportable -NotAfter (Get-Date).AddYears(10)
}
$result = Set-AuthenticodeSignature -LiteralPath ${quote(path)} -Certificate $cert -HashAlgorithm SHA256 -TimestampServer '${timestampServer}'
if ($result.SignerCertificate.Thumbprint -ne $cert.Thumbprint -or -not $result.TimeStamperCertificate) { throw "签名失败：$($result.StatusMessage)" }
Export-Certificate -Cert $cert -FilePath ${quote(certificate)} | Out-Null`}`;
}

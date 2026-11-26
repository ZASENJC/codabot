import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "@coda/file";
import { resolve } from "node:path";

const quotePowerShell = (value: string) => `'${value.replaceAll("'", "''")}'`;

function runPowerShell(script: string, env: NodeJS.ProcessEnv = process.env) {
  const command = `$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Import-Module "$PSHOME/Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1"
${script}`;
  execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(command, "utf16le").toString("base64")], { stdio: "inherit", env });
}

export function windowsSigningConfigured() {
  return Boolean(process.env.CODA_WINDOWS_SIGNING_PFX?.trim() || process.env.CODA_WINDOWS_SIGNING_PFX_BASE64?.trim());
}

// paths 可以是文件或目录，目录递归收集 .exe、.dll、.node。
export function signWindowsFiles(paths: string[]) {
  if (process.platform !== "win32") throw new Error("Authenticode 签名需要 Windows 环境。");
  if (!windowsSigningConfigured()) {
    console.log("未配置 Windows 签名证书，跳过签名。");
    return;
  }
  if (!process.env.CODA_WINDOWS_SIGNING_PASSWORD) throw new Error("缺少 CODA_WINDOWS_SIGNING_PASSWORD。");
  let pfxBase64 = process.env.CODA_WINDOWS_SIGNING_PFX_BASE64?.trim();
  if (!pfxBase64) {
    const pfxPath = resolve(process.env.CODA_WINDOWS_SIGNING_PFX!.trim());
    if (!existsSync(pfxPath)) throw new Error(`找不到 CODA_WINDOWS_SIGNING_PFX 指定的证书：${pfxPath}`);
    pfxBase64 = readFileSync(pfxPath).toString("base64");
  }
  // 证书与口令只经环境变量交给 PowerShell，不进命令行。经 SSH 公钥登录的会话取不到用户 DPAPI 主密钥，
  // 私钥只能临时导入计算机密钥库；签完删除该密钥容器。ACT: 进程被强制结束时可能残留在 MachineKeys 目录。
  runPowerShell(`
[byte[]]$bytes = [Convert]::FromBase64String($env:CODA_WINDOWS_SIGNING_PFX_BASE64)
$files = @(@(${paths.map(quotePowerShell).join(", ")}) | ForEach-Object {
  if (Test-Path -LiteralPath $_ -PathType Container) { Get-ChildItem -LiteralPath $_ -Recurse -File | Where-Object { $_.Extension -in '.exe', '.dll', '.node' } }
  else { Get-Item -LiteralPath $_ }
})
if ($files.Count -eq 0) { throw '没有找到要签名的 Windows 程序文件。' }
$cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new($bytes, $env:CODA_WINDOWS_SIGNING_PASSWORD, [Security.Cryptography.X509Certificates.X509KeyStorageFlags]'PersistKeySet,MachineKeySet')
try {
  $signed = 0
  foreach ($item in $files) {
    if ((Get-AuthenticodeSignature -LiteralPath $item.FullName).SignerCertificate) { continue }
    $result = Set-AuthenticodeSignature -LiteralPath $item.FullName -Certificate $cert -HashAlgorithm SHA256
    if ($result.SignerCertificate.Thumbprint -ne $cert.Thumbprint) { throw "签名失败：$($item.FullName)（$($result.StatusMessage)）" }
    $signed++
  }
  "Windows 签名：$signed 个文件已签名，$($files.Count - $signed) 个已有签名保持原样；签名者 $($cert.Subject)"
} finally {
  # Windows 兼容格式 PFX 的私钥在 CSP 容器里，须经 PrivateKey 取得并关闭持久化才会删除；GetRSAPrivateKey 返回的
  # RSACng 包装删不掉它（实测会残留）。PrivateKey 取不到时（CNG 私钥）才改用 GetRSAPrivateKey。
  try { $key = $cert.PrivateKey } catch { $key = [Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($cert) }
  if ($key -is [Security.Cryptography.RSACryptoServiceProvider]) { $key.PersistKeyInCsp = $false; $key.Clear() }
  elseif ($key -is [Security.Cryptography.RSACng]) { $key.Key.Delete() }
  $cert.Dispose()
}`, { ...process.env, CODA_WINDOWS_SIGNING_PFX_BASE64: pfxBase64 });
}

export function assertWindowsSigned(file: string) {
  runPowerShell(`if (-not (Get-AuthenticodeSignature -LiteralPath ${quotePowerShell(file)}).SignerCertificate) { throw ${quotePowerShell(`更新包里的程序未签名：${file}`)} }`);
}

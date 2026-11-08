import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, rmSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export default async function prepareWebviewSdk(projectDir: string) {
  const sdkVersion = "1.0.4191.47";
  const nsisDir = resolve(projectDir, "build/desktop/nsis");
  const sdkDir = join(nsisDir, `webViewSdk${sdkVersion}`);
  const webViewDir = join(nsisDir, "webview2");
  const sdkCore = join(sdkDir, "lib/net462/Microsoft.Web.WebView2.Core.dll");
  const sdkLicense = join(sdkDir, "LICENSE.txt");
  const sdkNotice = join(sdkDir, "NOTICE.txt");
  mkdirSync(webViewDir, { recursive: true });
  if (![sdkCore, sdkLicense, sdkNotice].every(existsSync)) {
    mkdirSync(sdkDir, { recursive: true });
    const archive = join(sdkDir, "webViewSdk.nupkg");
    try {
      await $`curl.exe --fail --location --max-time 120 --output ${archive} https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/${sdkVersion}/microsoft.web.webview2.${sdkVersion}.nupkg`;
      await $`tar.exe -xf ${archive} -C ${sdkDir} lib/net462/Microsoft.Web.WebView2.Core.dll LICENSE.txt NOTICE.txt`;
    } catch (error) {
      rmSync(sdkCore, { force: true });
      throw error;
    } finally {
      rmSync(archive, { force: true });
    }
  }
  const dependencies = await file(resolve(projectDir, ".hutch/dependencies.lock")).json();
  const electrobun = dependencies.objects.find((item: { type: string; platform: string }) => item.type === "electrobun" && item.platform === "windows-x64");
  const loader = join(webViewDir, "WebView2Loader.dll");
  const core = join(webViewDir, "Microsoft.Web.WebView2.Core.dll");
  copyFileSync(join(process.env.HUTCH_HOME ?? join(homedir(), ".hutch"), electrobun.relativeRoot, "WebView2Loader.dll"), loader);
  copyFileSync(sdkCore, core);
  copyFileSync(sdkLicense, join(webViewDir, "webView2SdkLicense.txt"));
  copyFileSync(sdkNotice, join(webViewDir, "webView2SdkNotice.txt"));
  const quote = (value: string) => `'${value.replaceAll("'", "''")}'`;
  await $`powershell.exe -NoProfile -NonInteractive -Command ${`
$ErrorActionPreference = 'Stop'
Import-Module "$PSHOME/Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1"
foreach ($file in @(${quote(loader)}, ${quote(core)})) {
  $signature = Get-AuthenticodeSignature -LiteralPath $file
  if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
    throw "Microsoft signature verification failed: $file"
  }
}`}`;
  return { webViewDir, core, loader };
}

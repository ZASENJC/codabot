#![allow(non_snake_case, clippy::disallowed_macros)]
use std::path::Path;

/// `codaWdkRoot` 指向微软 NuGet 包 `Microsoft.Windows.WDK.x64` 的 `c` 目录，由打包脚本设置。
fn main() {
    println!("cargo:rerun-if-env-changed=codaWdkRoot");
    let root = std::env::var("codaWdkRoot").expect("未设置 codaWdkRoot，请用 packDeviceScreenDriver.ts 构建");
    let lib = Path::new(&root).join("Lib");
    println!("cargo:rustc-link-search=native={}", lib.join("wdf/umdf/x64/2.31").display());
    println!("cargo:rustc-link-search=native={}", lib.join("10.0.26100.0/um/x64/iddcx/1.4").display());
    println!("cargo:rustc-link-lib=static:+whole-archive=WdfDriverStubUm");
    println!("cargo:rustc-link-lib=static=iddcxstub");
    println!("cargo:rustc-link-lib=ntdll");
}

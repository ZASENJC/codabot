//! 在构建机上打包随宿主发布的策略；目标平台运行时只读取内嵌字节。
#![allow(non_snake_case)]

use std::{env, path::PathBuf, process::Command};

fn main() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/bot");
    for name in [
        "buildPolicy.rs",
        "bundlePolicy.ts",
        "policyAdapter.js",
        "src",
    ] {
        println!("cargo:rerun-if-changed={}", package.join(name).display());
    }
    let status = Command::new("bun")
        .arg("--no-install")
        .arg(package.join("bundlePolicy.ts"))
        .arg(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"))
        .current_dir(package)
        .status()
        .expect("构建内置策略需要 Bun");
    assert!(status.success(), "内置 Bot 策略打包失败");
}

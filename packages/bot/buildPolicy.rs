//! 在构建机上用纯 Rust `coda-bundler`（`oxc`）打包随宿主发布的策略；目标平台运行时只读取内嵌字节。
#![allow(non_snake_case)]
// 构建脚本经 stdout 向 Cargo 输出指令。
#![allow(clippy::disallowed_macros)]

use std::{env, fs, path::PathBuf};

fn main() {
    let package =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo CARGO_MANIFEST_DIR"))
            .join("../../packages/bot");
    for name in ["buildPolicy.rs", "policyAdapter.js", "src", "data"] {
        println!("cargo:rerun-if-changed={}", package.join(name).display());
    }
    let bundled = coda_bundler::bundleBotPolicy(&package).expect("内置 Bot 策略打包失败");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    fs::write(out.join("botPolicy.js"), bundled).expect("写入内置 Bot 策略失败");
}

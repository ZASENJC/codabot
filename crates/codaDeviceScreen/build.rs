// 构建脚本经 stdout 向 Cargo 输出指令。
#![allow(clippy::disallowed_macros)]
/// 仓库中有已签名的驱动包时嵌入主程序。
fn main() {
    println!("cargo:rustc-check-cfg=cfg(driverPackage)");
    println!("cargo:rerun-if-changed=driver/package");
    if std::path::Path::new("driver/package/codaDeviceScreen.cat").exists() {
        println!("cargo:rustc-cfg=driverPackage");
    }
}

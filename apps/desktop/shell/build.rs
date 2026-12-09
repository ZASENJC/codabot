#![allow(non_snake_case)]
// 构建脚本经 stdout 向 Cargo 输出指令。
#![allow(clippy::disallowed_macros)]
fn main() {
    // 远控媒体工作进程与主程序同一个 exe：`windows` crate 以 raw-dylib 静态导入 mfplat.dll，
    // 缺 Media Foundation 的系统（N / KN 版未装媒体功能包等）会在进入 main 前就加载失败。
    // 改为延迟加载，只有远控工作进程 / 探测子进程真正调用 MF 时才加载，缺失时仅远控不可用。
    let windowsMsvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windowsMsvc && std::env::var_os("CARGO_FEATURE_PRODUCT_BOT").is_some() {
        println!("cargo:rustc-link-arg-bin=coda-desktop=/DELAYLOAD:mfplat.dll");
        println!("cargo:rustc-link-arg-bin=coda-desktop=delayimp.lib");
    }
    tauri_build::build();
}

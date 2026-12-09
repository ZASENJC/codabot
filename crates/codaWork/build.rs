#![allow(non_snake_case, non_upper_case_globals)]
// 构建脚本经 stdout 向 Cargo 输出指令。
#![allow(clippy::disallowed_macros)]
use std::{env, fs, path::{Path, PathBuf}};

const fallbackWorkerMjs: &str = r#"export default {
  async fetch() {
    return new Response(
      JSON.stringify({ ok: false, error: "APPS_WORKSPACE_NOT_BUNDLED" }),
      {
        status: 503,
        headers: { "content-type": "application/json; charset=utf-8" },
      },
    );
  },
};
"#;

fn watchDir(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_dir() {
            watchDir(&path);
        }
    }
}

fn main() {
    let manifestDir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let outDir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    println!(
        "cargo:rerun-if-changed={}",
        manifestDir.join("build.rs").display()
    );

    let workerRoot = manifestDir.join("../../apps/workspace");
    let workerEntry = workerRoot.join("src/worker.ts");
    println!("cargo:rerun-if-changed={}", workerRoot.display());
    println!("cargo:rerun-if-changed={}", workerEntry.display());

    let outFile = outDir.join("workspaceWorker.mjs");
    if workerEntry.is_file() {
        watchDir(&workerRoot.join("src"));
        let bundled = coda_bundler::bundleWorkerEsm(&workerRoot, "src/worker.ts")
            .unwrap_or_else(|e| panic!("打包 apps/workspace/src/worker.ts 失败：{e}"));
        fs::write(&outFile, bundled).expect("写入 workspaceWorker.mjs 失败");
    } else {
        fs::write(&outFile, fallbackWorkerMjs).expect("写入兜底 workspaceWorker.mjs 失败");
    }
}

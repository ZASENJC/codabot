#![allow(non_snake_case)]
// 构建脚本经 stdout 向 Cargo 输出指令。
#![allow(clippy::disallowed_macros)]
use serde_json::Value;
use std::{env, fs, path::PathBuf};

// 把已有工程契约、静态元数据与纯函数脚本编进宿主，编译期与运行时均不依赖外部 JS 运行时。
fn main() {
    let manifestDir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("Cargo CARGO_MANIFEST_DIR"),
    );
    let root = manifestDir.join("../..");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    println!("cargo:rerun-if-changed={}", manifestDir.join("build.rs").display());

    enum JsonShape {
        Array,
        Object,
        String,
    }

    let staticJsons = [
        (
            "packages/contracts/data/models.json",
            "models.json",
            JsonShape::Array,
        ),
        (
            "packages/bot/data/workPrompt.json",
            "workPrompt.json",
            JsonShape::String,
        ),
        (
            "packages/bot/data/builtinNames.json",
            "builtinNames.json",
            JsonShape::Object,
        ),
        (
            "packages/bot/data/botCards.json",
            "botCards.json",
            JsonShape::Object,
        ),
        (
            "packages/bot/data/appOperations.json",
            "appOperations.json",
            JsonShape::Array,
        ),
        (
            "crates/codaRuntime/data/canvasOperations.json",
            "canvasOperations.json",
            JsonShape::Array,
        ),
        (
            "crates/codaRuntime/data/mediaSchemas.json",
            "mediaSchemas.json",
            JsonShape::Object,
        ),
    ];

    for (relPath, outputName, shape) in staticJsons {
        let fullPath = root.join(relPath);
        println!("cargo:rerun-if-changed={}", fullPath.display());
        let raw = fs::read_to_string(&fullPath)
            .unwrap_or_else(|e| panic!("读取静态 JSON 失败 ({relPath})：{e}"));
        let parsed: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("解析静态 JSON 失败 ({relPath})：{e}"));
        let validShape = match shape {
            JsonShape::Array => parsed.is_array(),
            JsonShape::Object => parsed.is_object(),
            JsonShape::String => parsed.is_string(),
        };
        assert!(validShape, "静态 JSON 顶层结构不符合预期 ({relPath})");
        let compact = serde_json::to_vec(&parsed)
            .unwrap_or_else(|e| panic!("序列化静态 JSON 失败 ({relPath})：{e}"));
        fs::write(out.join(outputName), compact)
            .unwrap_or_else(|e| panic!("写入宿主静态 JSON 失败 ({outputName})：{e}"));
    }

    for (relPath, outputName) in [
        ("packages/contracts/src/projectManifest.ts", "manifest.js"),
        ("packages/contracts/src/nodeMenu.ts", "nodeMenu.js"),
    ] {
        let fullPath = root.join(relPath);
        println!("cargo:rerun-if-changed={}", fullPath.display());
        let source = fs::read_to_string(&fullPath)
            .unwrap_or_else(|e| panic!("读取契约源码失败 ({relPath})：{e}"));
        let js = coda_bundler::transpileTsModule(&source, relPath)
            .unwrap_or_else(|e| panic!("转译契约源码失败 ({relPath})：{e}"));
        fs::write(out.join(outputName), js)
            .unwrap_or_else(|e| panic!("写入契约脚本失败 ({outputName})：{e}"));
    }

    let probeRel = "apps/desktop/web/src/lib/browserCapabilities.ts";
    let probePath = root.join(probeRel);
    println!("cargo:rerun-if-changed={}", probePath.display());
    let probeSource = fs::read_to_string(&probePath)
        .unwrap_or_else(|e| panic!("读取浏览器能力预检源码失败 ({probeRel})：{e}"));
    let probeJs = coda_bundler::extractBrowserProbe(&probeSource, probeRel)
        .unwrap_or_else(|e| panic!("提取浏览器能力预检函数失败 ({probeRel})：{e}"));
    fs::write(out.join("browserProbe.js"), probeJs)
        .expect("写入浏览器能力预检脚本失败");
}

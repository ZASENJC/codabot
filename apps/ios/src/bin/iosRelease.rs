//! 统一构建的本机 iOS 目标。签名与导出仅使用本机现有材料，产物不加入公开上传列表。
#![allow(non_snake_case)]
#![allow(clippy::disallowed_macros)] // 构建命令仅向维护者输出阶段结果。
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

fn run(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "{} 未完成，退出状态 {status}",
            command.get_program().to_string_lossy()
        ));
    }
    Ok(())
}

fn build() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("iOS 构建需要安装 Xcode 的 Mac".into());
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let version = env::var("appVersion")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| manifest["version"].as_str().unwrap_or_default().to_owned());
    let mode = env::var("CODA_IOS_MODE").unwrap_or_else(|_| "unsigned".into());
    let signing = match mode.as_str() {
        "unsigned" => false,
        "archive" | "export" => true,
        _ => return Err("CODA_IOS_MODE 仅可取 unsigned、archive 或 export".into()),
    };
    if version.len() > 72 || !coda_core::update::validVersion(&version) {
        return Err("无效的 Coda 版本号".into());
    }
    let target =
        env::var_os("CODA_IOS_BUILD_DIR").map_or_else(|| root.join("build/ios"), PathBuf::from);
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    let target = target.canonicalize().map_err(|e| e.to_string())?;
    let out = target.join("outputs").join(&version);
    let archive = out.join("codaIos.xcarchive");
    let derived = target.join("derived");
    let packageCache = target.join("packages");
    let mut task = Command::new("xcodebuild");
    task.current_dir(&root)
        .env("appVersion", &version)
        .args([
            "-project",
            "apps/ios/codaIos.xcodeproj",
            "-scheme",
            "codaIos",
            "-configuration",
            "Release",
            "-destination",
            "generic/platform=iOS",
            "-disableAutomaticPackageResolution",
            "-derivedDataPath",
        ])
        .arg(&derived)
        .arg("-clonedSourcePackagesDirPath")
        .arg(&packageCache);
    if let Some(dir) = env::var_os("CARGO_TARGET_DIR") {
        let cargo = root.join(dir);
        task.arg(format!("CARGO_TARGET_DIR={}", cargo.display()));
    }
    task.arg(format!("appVersion={version}"));
    if !signing {
        run(task.args(["CODE_SIGNING_ALLOWED=NO", "build"]))?;
        let app = derived.join("Build/Products/Release-iphoneos/codaIos.app");
        verify(&app, &version)?;
        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let dest = out.join("codaIos.app");
        if dest.exists() {
            return Err("本版本已有本地应用，请使用新的 CODA_IOS_BUILD_DIR".into());
        }
        run(Command::new("ditto").arg(&app).arg(&dest))?;
        println!("iOS {version} 未签名应用已保存在本机");
        return Ok(());
    }
    let team = env::var("IOS_DEVELOPMENT_TEAM").map_err(|_| "签名归档需要 IOS_DEVELOPMENT_TEAM")?;
    if team.len() != 10
        || !team
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Err("签名团队标识无效".into());
    }
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    if archive.exists() || out.join("export").exists() {
        return Err("目标归档或导出目录已存在".into());
    }
    let plist = if mode == "export" {
        Some(options(&out)?)
    } else {
        None
    };
    task.arg(format!("DEVELOPMENT_TEAM={team}"))
        .arg("-archivePath")
        .arg(&archive)
        .arg("archive");
    let result = (|| {
        run(&mut task)?;
        let app = archive.join("Products/Applications/codaIos.app");
        verify(&app, &version)?;
        run(Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&app))?;
        if let Some(path) = &plist {
            run(Command::new("xcodebuild")
                .arg("-exportArchive")
                .arg("-archivePath")
                .arg(&archive)
                .arg("-exportPath")
                .arg(out.join("export"))
                .arg("-exportOptionsPlist")
                .arg(path))?;
            let hasIpa = fs::read_dir(out.join("export"))
                .map_err(|e| e.to_string())?
                .flatten()
                .any(|f| f.path().extension().is_some_and(|v| v == "ipa"));
            if !hasIpa {
                return Err("未生成可供分发的本地 IPA".into());
            }
        }
        println!("iOS {version} 已在本机完成 {mode}，未上传");
        Ok(())
    })();
    if let Some(plist) = plist {
        fs::remove_file(plist).map_err(|e| e.to_string())?;
    }
    result
}

fn verify(app: &Path, version: &str) -> Result<(), String> {
    let info = Command::new("plutil")
        .args(["-extract", "codaVersion", "raw", "-o", "-"])
        .arg(app.join("Info.plist"))
        .output()
        .map_err(|e| e.to_string())?;
    if !info.status.success()
        || String::from_utf8_lossy(&info.stdout).trim() != version
        || !app.join("codaIos").is_file()
    {
        return Err("iOS 应用内容或版本与本次构建不符".into());
    }
    Ok(())
}

fn options(out: &Path) -> Result<PathBuf, String> {
    let path =
        env::var_os("IOS_EXPORT_OPTIONS_PLIST").ok_or("本地导出需要 IOS_EXPORT_OPTIONS_PLIST")?;
    let read = Command::new("plutil")
        .args(["-convert", "json", "-o", "-", "--"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !read.status.success() {
        return Err("无法读取 iOS 导出配置".into());
    }
    let mut options: Value = serde_json::from_slice(&read.stdout).map_err(|e| e.to_string())?;
    if !options.is_object() || options.get("destination").is_some_and(|v| v != "export") {
        return Err("iOS 只允许导出到本机".into());
    }
    options["destination"] = json!("export");
    options["uploadSymbols"] = json!(false);
    options["manageAppVersionAndBuildNumber"] = json!(false);
    let output = out.join(format!("exportOptions{}.plist", std::process::id()));
    let mut open = fs::OpenOptions::new();
    open.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let mut file = open.open(&output).map_err(|e| e.to_string())?;
    file.write_all(options.to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    drop(file);
    if let Err(err) = run(Command::new("plutil")
        .args(["-convert", "xml1"])
        .arg(&output))
    {
        let _ = fs::remove_file(&output);
        return Err(err);
    }
    Ok(output)
}

fn main() -> ExitCode {
    match build() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}

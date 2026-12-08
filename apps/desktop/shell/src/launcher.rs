#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{env, io, process::Command};

fn main() -> io::Result<()> {
    let exe = env::current_exe()?;
    let app = exe
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .ok_or_else(|| io::Error::other("啟動程式不在安裝目錄"))?;
    let args: Vec<_> = env::args_os().skip(1).collect();
    match exe.file_stem().and_then(|name| name.to_str()) {
        Some("startupLauncher")
            if args.is_empty()
                || (args.len() == 1 && args[0].to_str() == Some("--start-hidden")) => {}
        Some("protocolLauncher")
            if args.len() == 1
                && args[0]
                    .to_str()
                    .is_some_and(|u| u.len() <= 8192 && u.starts_with("coda://")) => {}
        _ => return Err(io::Error::other("不接受此啟動參數")),
    }
    Command::new(app.join("bin/launcher.exe"))
        .args(args)
        .spawn()?;
    Ok(())
}

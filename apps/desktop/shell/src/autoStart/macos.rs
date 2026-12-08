use super::{AutoStartSpec, AutoStartState, startHiddenArg, validateExePath, writeFileAtomic};
use std::{fs, io, path::PathBuf};

fn plistPath(safeId: &str) -> Result<PathBuf, String> {
    let home =
        crate::layout::user_home_dir().map_err(|err| format!("无法获取用户主目录：{err}"))?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{safeId}.plist")))
}

fn xmlEscape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn buildPlist(safeId: &str, exe: &str, startHidden: bool) -> String {
    let escapedId = xmlEscape(safeId);
    let escapedExe = xmlEscape(exe);
    let hiddenArgEntry = if startHidden {
        format!("\n        <string>{}</string>", xmlEscape(startHiddenArg))
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{escapedId}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escapedExe}</string>{hiddenArgEntry}
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
</dict>
</plist>
"#
    )
}

pub(super) fn status(_spec: &AutoStartSpec, safeId: &str) -> Result<AutoStartState, String> {
    let path = plistPath(safeId)?;
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(AutoStartState {
                supported: true,
                enabled: false,
                startHidden: false,
            });
        }
        Err(err) => return Err(format!("检查开机自启配置失败：{err}")),
    };
    if !meta.is_file() {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    }
    let content =
        fs::read_to_string(&path).map_err(|err| format!("读取开机自启配置失败：{err}"))?;
    let hiddenTag = format!("<string>{startHiddenArg}</string>");
    let startHidden = content.contains(&hiddenTag);
    Ok(AutoStartState {
        supported: true,
        enabled: true,
        startHidden,
    })
}

pub(super) fn apply(
    _spec: &AutoStartSpec,
    safeId: &str,
    enabled: bool,
    startHidden: bool,
) -> Result<AutoStartState, String> {
    let path = plistPath(safeId)?;
    if enabled {
        let exePath =
            std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径：{err}"))?;
        let exe = validateExePath(&exePath)?;
        let content = buildPlist(safeId, &exe, startHidden);
        writeFileAtomic(&path, &content)?;
        return Ok(AutoStartState {
            supported: true,
            enabled: true,
            startHidden,
        });
    }
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("删除开机自启配置失败：{err}")),
    }
    Ok(AutoStartState {
        supported: true,
        enabled: false,
        startHidden,
    })
}

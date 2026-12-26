//! Linux 专属环境原语（非 Linux 目标下全部退化为空操作或原样透传，不影响 Windows / macOS / iOS / Android 行为）：
//! - 隔离工作子进程环境变量白名单透传（保护 Flatpak `LD_LIBRARY_PATH` 与 Linux `HOME`/字体目录）
//! - Linux 桌面启动器下的用户工具 `PATH` 补全（覆盖 nvm/fnm/volta/pnpm/mise/asdf/pyenv/uv/bun/cargo/snap/linuxbrew）
//! - Linux 网络与 FUSE 挂载卷检测（`statfs`，供 SQLite WAL 降级复用）
//! - Freedesktop XDG 目录规范解析（`XDG_DATA_HOME` 绝对路径校验、`user-dirs.dirs` 本地化目录解析）
//! - Flatpak 外部命令 `LD_LIBRARY_PATH` 清理
#![allow(non_snake_case, non_upper_case_globals)]

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
};

/// 对执行了 `env_clear()` 的隔离工作子进程，在 Linux 下恢复动态库与字体目录最小白名单；
/// 非 Linux 平台保持原有清空环境行为（Windows 仅保留系统根目录变量）。
pub fn applyIsolatedWorkerEnv(cmd: &mut Command) {
    cmd.env_clear();
    #[cfg(windows)]
    {
        for key in ["SYSTEMROOT", "SystemRoot", "WINDIR"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for key in [
            "LD_LIBRARY_PATH",
            "HOME",
            "XDG_DATA_HOME",
            "XDG_DATA_DIRS",
            "FONTCONFIG_FILE",
            "FONTCONFIG_PATH",
            "TZ",
        ] {
            if let Some(val) = std::env::var_os(key)
                && !val.is_empty()
            {
                cmd.env(key, val);
            }
        }
    }
}

/// 扫描多版本目录（如 `~/.nvm/versions/node/*/bin`），按目录名自然倒序返回存在的目标子目录。
#[cfg(target_os = "linux")]
fn collectVersionedBins(root: &Path, tail: &[&str], limit: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_by(|a, b| compareVersionName(b, a));
    let mut out = Vec::new();
    for name in names {
        let mut candidate = root.join(name);
        for seg in tail {
            candidate.push(seg);
        }
        if candidate.is_dir() {
            out.push(candidate);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn compareVersionName(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches(['v', 'V'])
            .split(['.', '-', '_'])
            .filter_map(|part| part.parse::<u64>().ok())
            .collect()
    };
    let va = parse(a);
    let vb = parse(b);
    match va.cmp(&vb) {
        std::cmp::Ordering::Equal => a.cmp(b),
        other => other,
    }
}

/// 返回 Linux 桌面启动器下常见的用户可执行程序搜索目录（去重，按优先级排列）；非 Linux 返回空列表。
pub fn userSearchDirs() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let mut dirs = Vec::new();
        let mut pushUnique = |dir: PathBuf| {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        };

        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            pushUnique(home.join(".local").join("bin"));
            pushUnique(home.join(".bun").join("bin"));
            pushUnique(home.join(".cargo").join("bin"));
            pushUnique(home.join(".volta").join("bin"));
            pushUnique(home.join(".npm-global").join("bin"));
            pushUnique(home.join(".local").join("share").join("pnpm"));
            pushUnique(home.join(".local").join("share").join("mise").join("shims"));
            pushUnique(home.join(".asdf").join("shims"));
            pushUnique(home.join(".pyenv").join("shims"));
            pushUnique(home.join(".antigravity").join("bin"));
            pushUnique(home.join("bin"));

            // nvm / fnm / uv 管理的版本目录（最多取最新 4 个有效版本，避免 PATH 过长）
            for dir in collectVersionedBins(&home.join(".nvm").join("versions").join("node"), &["bin"], 4)
            {
                pushUnique(dir);
            }
            let fnmRoot = std::env::var_os("XDG_DATA_HOME")
                .filter(|v| Path::new(v).is_absolute())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local").join("share"))
                .join("fnm")
                .join("node-versions");
            for dir in collectVersionedBins(&fnmRoot, &["installation", "bin"], 4) {
                pushUnique(dir);
            }
            let uvPythonRoot = std::env::var_os("XDG_DATA_HOME")
                .filter(|v| Path::new(v).is_absolute())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local").join("share"))
                .join("uv")
                .join("python");
            for dir in collectVersionedBins(&uvPythonRoot, &["bin"], 4) {
                pushUnique(dir);
            }

            let userBrew = home.join(".linuxbrew").join("bin");
            if userBrew.is_dir() {
                pushUnique(userBrew);
            }
        }

        let brew = PathBuf::from("/home/linuxbrew/.linuxbrew/bin");
        if brew.is_dir() {
            pushUnique(brew);
        }
        let snap = PathBuf::from("/snap/bin");
        if snap.is_dir() {
            pushUnique(snap);
        }
        pushUnique(PathBuf::from("/usr/local/bin"));
        pushUnique(PathBuf::from("/usr/bin"));
        pushUnique(PathBuf::from("/bin"));
        dirs
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Linux 下将 `base`（默认取当前进程 `PATH`）与 `userSearchDirs()` 去重合并；非 Linux 原样返回 `base` 或当前 `PATH`。
pub fn augmentedPath(base: Option<&OsStr>) -> OsString {
    let raw = base
        .map(OsStr::to_os_string)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    #[cfg(target_os = "linux")]
    {
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&raw)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        for dir in userSearchDirs() {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        std::env::join_paths(dirs).unwrap_or(raw)
    }
    #[cfg(not(target_os = "linux"))]
    {
        raw
    }
}

/// 检测路径所在文件系统是否为 Linux 网络文件系统或 FUSE（NFS / CIFS / SMB / SSHFS / FUSE / 9P 等）；
/// 非 Linux 平台恒返回 `false`。
pub fn isNetworkOrFuseFs(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let mut probe = Some(path);
        let existing = loop {
            match probe {
                Some(p) if p.as_os_str().is_empty() => break Path::new("."),
                Some(p) if p.exists() => break p,
                Some(p) => probe = p.parent(),
                None => return false,
            }
        };
        let Ok(cpath) = CString::new(existing.as_os_str().as_bytes()) else {
            return false;
        };
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(cpath.as_ptr(), &mut stat) };
        if rc != 0 {
            return false;
        }
        let fsType = u64::from(stat.f_type as u32);
        matches!(
            fsType,
            0x6969 // NFS_SUPER_MAGIC
                | 0xFF53_4D42 // CIFS_MAGIC_NUMBER
                | 0xFE53_4D42 // SMB2_MAGIC_NUMBER
                | 0x517B // SMB_SUPER_MAGIC
                | 0x6573_5546 // FUSE_SUPER_MAGIC (含 SSHFS / rclone / encfs 等)
                | 0x6573_5543 // FUSE_CTL_SUPER_MAGIC
                | 0x0102_1997 // V9FS_MAGIC (9P)
                | 0x5346_414F // AFS_SUPER_MAGIC
                | 0x00C3_6400 // CEPH_SUPER_MAGIC
                | 0x0BD0_0BD0 // LUSTRE_SUPER_MAGIC
                | 0x564C // NCP_SUPER_MAGIC
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

/// Linux 下按 Freedesktop XDG 规范解析用户数据目录：仅接受绝对路径的 `XDG_DATA_HOME`，否则回退 `$HOME/.local/share`；
/// 非 Linux 平台恒返回 `None`。
pub fn resolveXdgDataHome() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        if let Some(raw) = std::env::var_os("XDG_DATA_HOME") {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                return Some(p);
            }
        }
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        if !home.is_absolute() {
            return None;
        }
        Some(home.join(".local").join("share"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// 按 Freedesktop `user-dirs.dirs` 解析 Linux 本地化用户目录（如 `XDG_DESKTOP_DIR` -> `~/桌面`）；
/// 未配置或非 Linux 平台时直接返回 `$HOME/<fallbackName>`。
pub fn xdgUserDir(key: &str, fallbackName: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    #[cfg(target_os = "linux")]
    {
        let configHome = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let dirsFile = configHome.join("user-dirs.dirs");
        if let Ok(content) = std::fs::read_to_string(&dirsFile) {
            let prefix = format!("{key}=");
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') || !trimmed.starts_with(&prefix) {
                    continue;
                }
                let value = trimmed[prefix.len()..].trim();
                let unquoted = value
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(value);
                if unquoted.is_empty() {
                    continue;
                }
                let resolved = if let Some(rest) = unquoted.strip_prefix("$HOME/") {
                    home.join(rest)
                } else if unquoted == "$HOME" {
                    home.clone()
                } else {
                    let p = PathBuf::from(unquoted);
                    if p.is_absolute() {
                        p
                    } else {
                        continue;
                    }
                };
                return Some(resolved);
            }
        }
    }
    let _ = key;
    Some(home.join(fallbackName))
}

/// 当运行在 Linux Flatpak 沙箱内启动宿主机/外部二进制（如 bash、浏览器、xdg-open）时，
/// 移除 Flatpak 包装脚本注入的 `/app/lib` `LD_LIBRARY_PATH`，避免污染外部程序的动态库加载；
/// 非 Linux 平台为空操作。
pub fn stripFlatpakLibraryPath(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        let inFlatpak = std::env::var_os("FLATPAK_ID").is_some_and(|v| !v.is_empty());
        if !inFlatpak {
            return;
        }
        let Some(current) = std::env::var_os("LD_LIBRARY_PATH") else {
            return;
        };
        let filtered: Vec<PathBuf> = std::env::split_paths(&current)
            .filter(|p| p != Path::new("/app/lib") && p != Path::new("/app/lib/"))
            .collect();
        if filtered.is_empty() {
            cmd.env_remove("LD_LIBRARY_PATH");
        } else if let Ok(joined) = std::env::join_paths(filtered) {
            cmd.env("LD_LIBRARY_PATH", joined);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cmd;
    }
}

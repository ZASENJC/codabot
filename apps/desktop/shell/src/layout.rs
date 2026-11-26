use coda_core::storage::{DataRoots, TrustedLayout};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub struct Layout {
    pub root: PathBuf,
    pub assets: PathBuf,
    pub bun: PathBuf,
    pub install: PathBuf,
}

#[cfg(not(debug_assertions))]
fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::other("無法辨識 Coda Bot 安裝位置"))
}

fn env_absolute_path(key: &str) -> io::Result<Option<PathBuf>> {
    let Some(raw) = env::var_os(key).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        Ok(Some(path))
    } else {
        Ok(Some(env::current_dir()?.join(path)))
    }
}

fn user_home_dir() -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = env_absolute_path("USERPROFILE")? {
            return Ok(profile);
        }
        if let (Some(drive), Some(path)) = (
            env::var_os("HOMEDRIVE").filter(|v| !v.is_empty()),
            env::var_os("HOMEPATH").filter(|v| !v.is_empty()),
        ) {
            let mut combined = PathBuf::from(drive);
            combined.push(path);
            if combined.is_absolute() {
                return Ok(combined);
            }
            return Ok(env::current_dir()?.join(combined));
        }
    }
    if let Some(home) = env_absolute_path("HOME")? {
        return Ok(home);
    }
    Err(io::Error::other("無法辨識使用者主目錄"))
}

impl Layout {
    pub fn resolve_data_roots(&self) -> io::Result<(DataRoots, bool, bool)> {
        let home = user_home_dir()?;
        let data_override = env_absolute_path("CODA_DATA_DIR")?;
        let bot_override = env_absolute_path("CODA_BOT_HOME")?;
        let xdg_data_home = env_absolute_path("XDG_DATA_HOME")?;
        let inject_bot_home = cfg!(debug_assertions) || cfg!(windows) || bot_override.is_some();
        let isolated_vault_profile = cfg!(debug_assertions) || data_override.is_some();
        let roots = DataRoots::resolve(TrustedLayout {
            install: &self.install,
            home: &home,
            dataOverride: data_override.as_deref(),
            botOverride: bot_override.as_deref(),
            xdgDataHome: xdg_data_home.as_deref(),
            tauriDev: cfg!(debug_assertions),
        })
        .map_err(|err| io::Error::other(format!("無法解析桌面資料目錄：{}", err.code())))?;
        Ok((roots, inject_bot_home, isolated_vault_profile))
    }

    pub fn load() -> io::Result<Self> {
        #[cfg(debug_assertions)]
        {
            let shell = Path::new(env!("CARGO_MANIFEST_DIR"));
            let repo = shell.join("../../..").canonicalize()?;
            let bun = env::var_os("CODA_DEV_BUN")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && path.is_file())
                .ok_or_else(|| io::Error::other("請用 bun run dev 啟動桌面開發環境"))?;
            Ok(Self {
                bun,
                assets: shell.join("src"),
                root: repo.clone(),
                install: repo,
            })
        }
        #[cfg(not(debug_assertions))]
        {
            let exe = env::current_exe()?;
            let root = parent(parent(&exe)?)?.to_owned();
            #[cfg(target_os = "macos")]
            let (root, install) = (root.join("Resources"), parent(parent(&root)?)?.to_owned());
            #[cfg(not(target_os = "macos"))]
            let install = parent(&root)?.to_owned();
            #[cfg(target_os = "macos")]
            let assets = root.join("app");
            #[cfg(not(target_os = "macos"))]
            let assets = root.join("Resources/app");
            let bun = root
                .join("bin")
                .join(format!("bun{}", env::consts::EXE_SUFFIX));
            Ok(Self {
                root,
                assets,
                bun,
                install,
            })
        }
    }
}

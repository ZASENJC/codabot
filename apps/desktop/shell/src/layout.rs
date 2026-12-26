use coda_core::storage::{DataRoots, TrustedLayout};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub struct Layout {
    pub assets: PathBuf,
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

pub(crate) fn user_home_dir() -> io::Result<PathBuf> {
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
        #[cfg(target_os = "linux")]
        let xdg_data_home = coda_core::linuxEnv::resolveXdgDataHome();
        #[cfg(not(target_os = "linux"))]
        let xdg_data_home = env_absolute_path("XDG_DATA_HOME")?;
        let inject_bot_home = cfg!(debug_assertions) || cfg!(windows) || bot_override.is_some();
        let isolated_vault_profile =
            cfg!(debug_assertions) || data_override.is_some() || crate::native::currentAppProduct() != "bot";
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
            Ok(Self {
                assets: repo.join("build"),
                install: repo,
            })
        }
        #[cfg(not(debug_assertions))]
        {
            let exe = env::current_exe()?;
            let root = parent(parent(&exe)?)?.to_owned();
            #[cfg(target_os = "macos")]
            let (root, install) = (root.join("Resources"), parent(parent(&root)?)?.to_owned());
            #[cfg(target_os = "linux")]
            let install = if parent(&exe)?.file_name() == Some(std::ffi::OsStr::new("bin"))
                && root.file_name() != Some(std::ffi::OsStr::new("app"))
            {
                // Linux 打包布局为 `<appDir>/bin/launcher` + `<appDir>/Resources/app`：
                // 自更新布局为 `<install>/app/bin/launcher`（`root` 为 `app/`），必须保持 `parent(&root)`，
                // 使 `data/` 与 `app/` 同级，防止下次自更新换包删除旧 `app/` 时误删全部用户数据；
                // 其余目录（`/opt/<appDir>`、Flatpak `/app/<appDir>` 或便携解压目录）取 `root`：
                // 便携目录落到 `<appDir>/data`（不污染上级父目录），系统只读安装由 `DataRoots::resolve`
                // 自动回退到 `<XDG_DATA_HOME 或 ~/.local/share>/coda-<product>/data`。
                root.clone()
            } else {
                parent(&root)?.to_owned()
            };
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            let install = parent(&root)?.to_owned();
            #[cfg(target_os = "macos")]
            let assets = root.join("app");
            #[cfg(not(target_os = "macos"))]
            let assets = root.join("Resources/app");
            Ok(Self { assets, install })
        }
    }
}

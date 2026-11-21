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

impl Layout {
    pub fn load() -> io::Result<Self> {
        // 開發程式只讀工作樹內的 stage，不從 PATH 啟動任意 Bun。
        #[cfg(debug_assertions)]
        {
            let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .canonicalize()?;
            let root = repo.join("build/tauri");
            Ok(Self {
                bun: root
                    .join("bin")
                    .join(format!("bun{}", env::consts::EXE_SUFFIX)),
                assets: root.join("app"),
                root,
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

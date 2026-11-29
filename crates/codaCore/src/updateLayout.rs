//! 更新歸檔的布局版本。`version.json` 的 `layoutVersion` 隨歸檔被已簽名的 tar SHA-256 覆蓋，
//! 缺省或 1 是現行帶 Bun 的 sidecar 布局，2 是單 Rust 宿主布局（N5-B 起產出），其餘值一律拒絕。
//! 歸檔掃描（下載後）與解包後的目錄檢查（安裝助手）共用同一份必需檔案表。
use super::{Error, Result, json};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// 現行布局：Bun sidecar 與 `app/sidecar.js`。
pub const bunLayout: u32 = 1;
/// 單 Rust 宿主布局：沒有 Bun 與 sidecar，改為驗真實宿主、助手與靜態資源。
pub const nativeLayout: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Bun,
    Native,
}

impl Layout {
    /// 缺欄位視為現行布局；已知值之外（含 0、更大的版本）一律不當成可安裝的歸檔。
    pub fn parse(version: Option<u32>) -> Result<Self> {
        match version {
            None | Some(bunLayout) => Ok(Self::Bun),
            Some(nativeLayout) => Ok(Self::Native),
            Some(_) => Err(Error::Conflict("更新歸檔的布局版本未知")),
        }
    }
}

#[derive(Debug)]
pub struct Required {
    /// 相對頂層目錄（`Coda Bot.app` 或 `CodaBot`）。
    pub path: PathBuf,
    /// 只在 Unix 檢查執行位；現行布局不加這項要求，維持原行為。
    pub executable: bool,
}

pub fn topDir(os: &str) -> &'static str {
    if os == "macos" {
        "Coda Bot.app"
    } else {
        "CodaBot"
    }
}

/// `version.json` 相對頂層目錄的位置。
pub fn infoPath(os: &str) -> PathBuf {
    PathBuf::from(resources(os)).join("version.json")
}

fn resources(os: &str) -> &'static str {
    if os == "macos" {
        "Contents/Resources"
    } else {
        "Resources"
    }
}

/// 各布局在該平台上的必需檔案。ACT: 內置策略編譯進宿主可執行檔（`include_str!`），
/// 由宿主、tar 摘要與平台簽名共同覆蓋，沒有獨立檔案；若 N5-B 改為隨包檔案，在此補一行。
pub fn required(layout: Layout, os: &str) -> Result<Vec<Required>> {
    let helper = match os {
        "macos" | "linux" => "codaUpdate",
        "windows" => "codaUpdate.exe",
        _ => return Err(Error::Configuration("不支援的更新平台")),
    };
    let res = resources(os);
    let item = |path: String, executable: bool| Required {
        path: PathBuf::from(path),
        executable,
    };
    Ok(match layout {
        Layout::Bun => vec![
            item(format!("{res}/app/sidecar.js"), false),
            item(format!("{res}/app/{helper}"), false),
        ],
        Layout::Native => {
            let host = match os {
                "macos" => "Contents/MacOS/coda-desktop",
                "windows" => "bin/launcher.exe",
                _ => "bin/launcher",
            };
            let mut files = vec![
                item(host.into(), true),
                item(format!("{res}/app/{helper}"), true),
                item(format!("{res}/app/web/index.html"), false),
            ];
            if os == "macos" {
                files.push(item("Contents/Info.plist".into(), false));
            }
            files
        }
    })
}

#[derive(Deserialize)]
struct Probe {
    layoutVersion: Option<u32>,
}

pub struct Archive {
    pub layout: Layout,
    /// 歸檔內 `version.json` 的原始位元組，由下載器解析其餘欄位。
    pub info: Vec<u8>,
}

struct Seen {
    usable: bool,
    executable: bool,
}

/// 掃描未壓縮 tar（不解包）：找出 `version.json`，依其布局版本逐項核對必需檔案是
/// 非空的一般檔案（連結、目錄、空檔都不算，重複項一律拒絕）；原生布局在 Unix 上還要有執行位。
pub fn inspectArchive(tar: impl Read, os: &str) -> Result<Archive> {
    let top = Path::new(topDir(os));
    let infoFile = top.join(infoPath(os));
    let mut seen = HashMap::new();
    for layout in [Layout::Bun, Layout::Native] {
        for file in required(layout, os)? {
            seen.insert(top.join(file.path), None::<Seen>);
        }
    }
    let mut info = None;
    for entry in tar::Archive::new(tar).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if path == infoFile {
            if info.is_some() || !entry.header().entry_type().is_file() || entry.size() > 65536 {
                return Err(Error::InvalidDocument("安裝資訊重複或無效"));
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            info = Some(data);
        } else if let Some(slot) = seen.get_mut(&path) {
            let usable = entry.header().entry_type().is_file() && entry.size() > 0;
            let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
            if slot.replace(Seen { usable, executable }).is_some() {
                return Err(Error::InvalidDocument("必需檔案在歸檔中重複"));
            }
        }
    }
    let info = info.ok_or(Error::Conflict("更新歸檔缺少安裝資訊"))?;
    let layout = Layout::parse(json::<Probe>(&info, 65536)?.layoutVersion)?;
    for file in required(layout, os)? {
        let found = seen.get(&top.join(&file.path)).and_then(Option::as_ref);
        if !found.is_some_and(|f| f.usable && (!file.executable || os == "windows" || f.executable))
        {
            return Err(Error::Conflict("更新歸檔缺少該布局必需的檔案"));
        }
    }
    Ok(Archive { layout, info })
}

/// 解包後的檢查：不跟隨連結，每項須是非空一般檔，原生布局在 Unix 上須帶執行位。
pub fn checkTree(layout: Layout, os: &str, app: &Path) -> Result<()> {
    for file in required(layout, os)? {
        let meta = fs::symlink_metadata(app.join(&file.path))
            .map_err(|_| Error::Conflict("新版缺少該布局必需的檔案"))?;
        if !meta.is_file() || meta.len() == 0 || (file.executable && !hasExecuteBit(&meta)) {
            return Err(Error::Conflict("新版必需檔案不是有效的一般檔案"));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn hasExecuteBit(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn hasExecuteBit(_: &fs::Metadata) -> bool {
    true
}
